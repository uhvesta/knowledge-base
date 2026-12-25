//! What each kind of name in TypeScript and JavaScript code leads to.

mod common;

use common::{filled, leads, outline, read};

#[test]
fn imports_lead_to_the_file_that_has_it() {
    leads(&[
        (
            "src/app.tsx",
            "import Page, { $1load, LIMIT as $2most } from \"./page\";
import * as api from \"@/api\";
import type { $3Row } from \"./types.js\";

export function App() {
  $1load($2most);
  api.$4get();
  return <$5Page rows={[]} />;
}
",
        ),
        (
            "src/page.tsx",
            "export async function ^1load(n: number) {}
export const ^2LIMIT = 3;
export default function ^5Page({ rows }: { rows: string[] }) { return null; }
",
        ),
        ("src/types.ts", "export interface ^3Row { id: string }\n"),
        ("src/api/index.ts", "export * from \"./get\";\n"),
        ("src/api/get.ts", "export const ^4get = () => 1;\n"),
        (
            "tsconfig.json",
            "{\n  // where things are\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"], }, },\n}\n",
        ),
    ]);
}

#[test]
fn members_go_by_the_type_before_them() {
    leads(&[(
        "a.ts",
        "interface Row { ^1id: string; tags?: Tag[] }
interface Tag { ^2text: string }
type Rows = Map<string, Row>;
class Store {
  ^3rows: Rows = new Map();
  ^4last?: Row;
  constructor(private ^5db: Db) {}
  ^6find(id: string): Row | undefined { return this.$3rows.get(id); }
  async ^7load() { this.$4last = await this.$5db.$8fetch(); return this.last; }
}
class Db { async ^8fetch(): Promise<Row> { return { $1id: \"a\" }; } }
async function f(store: Store, rows: Row[]) {
  store.$6find(\"a\")?.$1id;
  (await store.$7load())!.$1id;
  rows.filter(r => r.$1id).map(r => r.tags![0]).forEach(t => t.$2text);
  for (const { $1id } of rows) {}
}
",
    )]);
}

#[test]
fn variables_and_values_without_types() {
    leads(&[(
        "a.js",
        "const ^1shop = { ^2open: true, ^3sell(item) { return $4price(item); } };
function ^4price(^5item) { let ^6n = 1; { let ^7n = 2; $7n; } return $5item + $6n; }
$1shop.$3sell($1shop.$2open);
class Base { ^8go() {} }
class Next extends Base { go() { super.$8go(); } }
",
    )]);
}

#[test]
fn require_is_an_import() {
    leads(&[
        (
            "lib/a.js",
            "const { $1run } = require(\"./b\");
const Cursor = require(\"./cursor\");
$1run(new $2Cursor().$3next());
",
        ),
        ("lib/b.js", "function ^1run() {}\nmodule.exports = { run };\n"),
        ("lib/cursor.js", "module.exports = class ^2Cursor { ^3next() {} };\n"),
    ]);
}

#[test]
fn each_part_of_a_union_has_its_own() {
    leads(&[(
        "a.ts",
        "type Min = { kind: \"min\"; ^1message: string };
type Max = { kind: \"max\"; ^1message: string };
function f(check: Min | Max) { return check.$1message; }
",
    )]);
}

#[test]
fn what_a_package_gives_is_outside() {
    let read = read(&[(
        "a.ts",
        "import { $1useState } from \"react\";\n$1useState(1);\n$2console.$3log([1].$4map(String));\n",
    )]);
    for n in 1..=4 {
        for name in read.name(n) {
            assert!(name.answer.outside, "${n}: {:?}", name.answer);
        }
    }
}

#[test]
fn an_outline_has_functions_wherever_theyre_written() {
    let files = [(
        "src/a.ts",
        "const MOST = 3;
let count = 0;
export const add = (a: number) => a;
export function pick(a: string): string;
export function pick(a: number): number;
export function pick(a: any) {
  const inner = () => { button({ onClick: () => add(1) }); };
  const own = { get() {} };
  return { read() {}, write: () => {} };
}
class Row extends Base {
  name = 1;
  draw = () => {};
  size() {}
}
interface Shape { area(): number }
type Pair = [number, number];
export const api = { get() {}, put: () => {} };
Row.prototype.old = function () {};
",
    )];
    assert_eq!(
        outline(&files, "src/a.ts"),
        [
            "const MOST 1-1",
            "function add 3-3",
            "function pick 6-10",
            "function pick.inner 7-7",
            "function pick.read 9-9",
            "function pick.write 9-9",
            "class Row 11-15",
            "function Row.draw 13-13",
            "function Row.size 14-14",
            "interface Shape 16-16",
            "declaration Shape.area 16-16",
            "alias Pair 17-17",
            "const api 18-18",
            "function api.get 18-18",
            "function api.put 18-18",
            "function Row.old 19-19",
        ]
    );
}

#[test]
fn tests_go_by_what_theyre_told_to_be_called() {
    let files = [(
        "src/a.test.ts",
        "import { add } from \"./a\";
function help() {}
beforeEach(() => { help(); });
describe(\"adding\", () => {
  describe(\"numbers\", () => {
    it(\"adds two\", async () => {
      add(1);
    });
    it.each([1, 2])(\"adds %i\", (n) => {});
  });
  test.skip(`isn't slow`, () => {});
});
test(\"alone\", () => {});
",
    )];
    assert_eq!(
        outline(&files, "src/a.test.ts"),
        [
            "*function help 2-2",
            "*function beforeEach 3-3",
            "*function adding › numbers.adds two 6-8",
            "*function adding › numbers.adds %i 9-9",
            "*function adding.isn't slow 11-11",
            "*function alone 13-13",
        ]
    );
    // Elsewhere, `test(…)` is only a call.
    assert_eq!(outline(&[("src/a.ts", files[0].1)], "src/a.ts"), ["function help 2-2"]);
}

#[test]
fn a_new_one_runs_its_constructor() {
    let read = read(&[(
        "a.ts",
        "class Base { constructor() {} area() {} }
class Row extends Base { area() {} }
class Cell extends Base { constructor() { $1super(); } }
new $2Row(); new $3Cell();
",
    )]);
    let line = |n: u32| -> Vec<u32> {
        let name = &read.name(n)[0];
        name.runs.iter().map(|&d| read.index.place(d).line).collect()
    };
    assert_eq!((line(1), line(2), line(3)), (vec![1], vec![1], vec![3]));
    assert_eq!(filled(&read), ["1 area: 2"]);
}

#[test]
fn a_list_is_of_what_goes_in_it() {
    leads(&[(
        "a.ts",
        "class Row { ^1draw() {} }
function useRow(): [string, Row] { return null as any; }
const rows = [];
const by = new Map();
rows.push(new Row());
by.set(\"a\", new Row());
rows[0].$1draw();
for (const row of rows) row.$1draw();
by.get(\"a\").$1draw();
const [, row] = useRow();
row.$1draw();
",
    )]);
}
