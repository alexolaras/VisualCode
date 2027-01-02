namespace Shop.Audit
{
    public class AuditedAttribute : Attribute;

    public record Receipt<T>(T Value);

    public static class Receipt
    {
        public static void Print<T>(Receipt<T> receipt) => Console.WriteLine(receipt.Value);
    }
}
