namespace Shop.Pricing;

public interface IPriceRule
{
    decimal Apply(decimal amount);
}

public class Discount(decimal percent) : IPriceRule
{
    public decimal Apply(decimal amount) => amount * (1 - percent / 100);
}

public static class Money
{
    public static decimal Rounded(this decimal amount) => Math.Round(amount, 2);
}
