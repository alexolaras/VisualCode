using Rule = Shop.Pricing.IPriceRule;
using Shop.Pricing;

namespace Shop;

public partial class Order
{
    public decimal Pay(Rule rule)
    {
        var total = _lines.Sum(line => rule.Apply(line.Price));
        return total.Rounded();
    }
}
