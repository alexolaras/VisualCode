namespace Microsoft.Extensions.DependencyInjection;

public static class ShopRegistration
{
    public static object? GetOrder(this IServiceProvider services) => services.GetService(typeof(Shop.Order));
}
