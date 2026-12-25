using System;
using static Shop.Core.Rounding;
using Rule = Shop.Core.Pricing.IPriceRule;

[assembly: InternalsVisibleTo("Shop.Tests")]

namespace Shop.Core.Orders;

/// <summary>What a customer wants to buy.</summary>
/// <remarks>Split over two files.</remarks>
#pragma warning disable CS1591
[Table("orders"), Serializable]
public partial class Order(int id) : Entity(id), IPriced, Shared.IExport<Order>
{
    private readonly List<OrderLine> _lines = new();
    public const int Limit = 100;

    public event EventHandler? Changed;

    /// <summary>Open until it is paid.</summary>
    public OrderState State { get; private set; } = OrderState.Open;

    public decimal Total => _lines.Sum(line => line.Total);

    public Address? ShipTo
    {
        get => _shipTo ?? Lookup(Id);
        set { _shipTo = value; Changed?.Invoke(this, EventArgs.Empty); }
    }

    public Order() : this(0) { }

    ~Order() => Release();

    #region Lines
    public OrderLine this[int index] => _lines[index];

    public async Task<Result<Receipt>> PayAsync<TGateway>(TGateway gateway, Rule rule, params Coupon[] coupons)
        where TGateway : IGateway, new()
    {
        if (State == OrderState.Paid || gateway is Offline)
        {
            throw new InvalidOperationException(nameof(State));
        }

        var amount = coupons.Aggregate(rule.Apply(Total), (sum, coupon) => coupon.Apply(sum)).Rounded();
        var receipt = await gateway.ChargeAsync<Receipt>(amount) as Receipt;
        State = OrderState.Paid;
        this.Attempts++;
        _ = Log(receipt);
        return Result.Ok(receipt! with { Number = Next() });

        static int Next() => Interlocked.Increment(ref _counter);
    }
    #endregion

    void IPriced.Reprice(IReadOnlyDictionary<string, decimal> prices)
    {
        foreach (OrderLine line in _lines)
        {
            line.Price = prices[line.Sku];
        }

        (_discount, Note) = (0, null);
    }

    public static Order operator +(Order left, OrderLine right) => left.Add(right);

    public static implicit operator int(Order order) => order.Id;
}

public record OrderLine(string Sku, int Count = 1)
{
    public decimal Price { get; set; }
    public decimal Total => Count * Price;
}

public readonly record struct Address(string City);

public enum OrderState : byte
{
    [Display(Name = "Open")] Open,
    Paid = 10,
}

public interface IPriced : IEntity, Shared.IExport
{
    void Reprice(IReadOnlyDictionary<string, decimal> prices);
}

/// A type may share its name with others that take another number of type parameters.
public class Result
{
    public static Result<T> Ok<T>(T value) => new Result<T> { Value = value };
}

public class Result<T> : Result
{
    public required T Value { get; init; }

    public string Describe(object other) => other switch
    {
        Result<int> { Value: > 0 } => "number",
        OrderLine line => line.Sku,
        Address => "address",
        _ => $"{Format(other)}",
    };
}

public delegate Task Handler<in TEvent>(TEvent message);

public static class OrderExtensions
{
#if DEBUG
    public static void Dump(this Order order) => Console.WriteLine(order);
#endif

    extension(Order order)
    {
        public bool IsPaid() => order.State is OrderState.Paid;
    }
}

public partial class Order
{
    [Obsolete("Use Total", DiagnosticId = nameof(Total))]
    public bool IsLate(Order other) =>
        other is { State: OrderState.Open, _lines.Count: > Limit } && other._lines.Exists(IsOpen<int>)
        && Limits.All.TryGetValue(key: other.Id, out var limit) && this.State is OrderState.Paid
        && other?.ShipTo?.City == Shop.Core.Config.City;
}
