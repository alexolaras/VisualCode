export interface Item {
  name: string;
}

export function describe(item: Item): string {
  return item.name;
}
