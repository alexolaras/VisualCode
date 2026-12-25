import type { Price } from "../price";

export interface Rule {
  name: string;
  apply(price: Price): Price;
}

class Discount implements Rule {
  name = "discount";

  apply(price: Price) {
    return price / 2;
  }
}

class Coupon extends Discount {
  apply(price: Price) {
    return super.apply(price) - 1;
  }
}

const gift: Rule = { name: "gift", apply: () => 0 };

export const rules: Rule[] = [new Coupon(), gift];

export function total(price: Price) {
  return rules.reduce((price, rule) => rule.apply(price), price);
}
