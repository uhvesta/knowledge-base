//! What each kind of name in TypeScript and JavaScript code leads to.

mod common;

use common::{leads, read};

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
