import { Cart, format } from "@shop/core";
import { Button } from "./Button";

const loadHelp = () => import("./help.js");

export function App() {
  const cart = new Cart().add({ price: 1, count: 2 });
  return <Button label={format(cart.total)} onClick={loadHelp} />;
}
