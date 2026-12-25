using Rule = Shop.Pricing.IPriceRule;
using Shop.Audit;
using Shop.Pricing;

namespace Shop;

public partial class Order
{
    public decimal Pay(Rule rule)
    {
        var total = _lines.Sum(line => rule.Apply(line.Price));
        OnPaid(new Receipt<decimal>(total));
        return total.Rounded();
    }

    partial void OnPaid(Receipt<decimal> receipt) => Receipt.Print(receipt);
}
