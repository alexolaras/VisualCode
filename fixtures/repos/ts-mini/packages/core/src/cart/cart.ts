import { format, type Price } from "../price";
import type { Line } from "./line";

export class Cart {
  #lines: Line[] = [];

  add(line: Line) {
    this.#lines.push(line);
    return this;
  }

  get total(): Price {
    const sum = (total: Price, line: Line) => total + line.count * line.price;
    return this.#lines.reduce(sum, 0);
  }

  toString() {
    function describe(price: Price) {
      return format(price, "$");
    }
    return describe(this.total);
  }
}
