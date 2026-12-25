export type Price = number;

export const TAX = 0.19;

/** Three declarations, one block. */
export function format(price: Price): string;
export function format(price: Price, currency: string): string;
export function format(price: Price, currency = "€"): string {
  return withTax(price).toFixed(2) + currency;
}

const withTax = (price: Price) => price * (1 + TAX);
