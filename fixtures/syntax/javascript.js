import { base } from "./base.js";

/**
 * Doc comment.
 */
export class Store extends base.Emitter {
  items = [];
  add = (item) => this.items.push(item);
  static create() {
    return new Store();
  }
  *entries() {
    yield* this.items;
  }
}

class Child extends Store {}

module.exports.run = function () {};
var legacy = function () {
  return helper(1);
};
export async function* stream() {}
export const view = <Store items={[]} />;

require("./setup");
const { old } = require("./old");
