using Shop;

// Outside of any type, as in most programs since C# 9.
var builder = WebApplication.CreateBuilder(args);
Configure(builder);
await builder.Build().RunAsync();

static void Configure(WebApplicationBuilder builder)
{
    builder.Services.AddShop(new ShopOptions { Name = "corner" });
}

public partial class Program
{
    partial void OnStarted();
}

internal class ShopOptions
{
    public string? Name { get; set; }
}
