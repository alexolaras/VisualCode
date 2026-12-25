using Shop;
using Shop.Pricing;

Order order = new();
order.Add(new OrderLine("a", 10));
Console.WriteLine(order.Pay(new Discount(5)));
