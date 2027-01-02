using Shop.Audit;

namespace Shop;

public record OrderLine(string Sku, decimal Price);

[Audited]
public partial class Order(int id)
{
    private readonly List<OrderLine> _lines = [];

    public int Id => id;

    public Order() : this(0) { }

    public void Add(OrderLine line) => _lines.Add(line);

    partial void OnPaid(Receipt<decimal> receipt);
}
