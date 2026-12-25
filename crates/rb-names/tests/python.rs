//! What each kind of name in Python code leads to.

mod common;

use common::{filled, leads, outline, read};

#[test]
fn imports_lead_to_the_module_that_has_it() {
    leads(&[
        (
            "src/shop/app.py",
            "from .store import $1Store, LIMIT as $2most
from shop import util
import shop.util

def run():
    $1Store($2most)
    util.$3clean()
    shop.util.$3clean()
",
        ),
        ("src/shop/store.py", "^2LIMIT = 3\n\nclass ^1Store:\n    pass\n"),
        ("src/shop/util.py", "def ^3clean():\n    pass\n"),
        ("src/shop/__init__.py", ""),
    ]);
}

#[test]
fn members_go_by_the_type_before_them() {
    leads(&[(
        "a.py",
        "from dataclasses import dataclass

@dataclass
class Row:
    ^1id: str
    ^2size: int = 0

class Base:
    def ^3close(self): ...

class Store(Base):
    ^4limit = 3

    def __init__(self, ^5rows: list[Row]):
        self.^6rows = $5rows
        self.by_id: dict[str, Row] = {}

    @property
    def ^7first(self) -> \"Row\":
        return self.$6rows[0]

    def ^8find(self, id) -> Row | None:
        return self.by_id.get(id)

def f(store: Store):
    store.$7first.$1id
    store.$8find(\"a\").$2size
    store.$3close()
    [r.$1id for r in store.$6rows if r.$2size]
    for key, row in store.by_id.items():
        row.$1id
    Row($1id=\"a\", $2size=store.$4limit)
    Store($5rows=[])
",
    )]);
}

#[test]
fn a_variable_is_the_last_one_above() {
    leads(&[(
        "a.py",
        "import sys

^1count = 0

def f(items):
    global count
    $1count += 1
    ^2text = \"\"
    for ^3item in items:
        $3item
        $2text
    ^4text = $2text.strip()
    with open($4text) as ^5file, open(\"b\"):
        $5file
    try:
        pass
    except OSError as ^6e:
        $6e
    return lambda ^7x: ($7x, $4text)
",
    )]);
}

#[test]
fn pythons_own_library_is_outside() {
    let read = read(&[
        ("app/logging.py", "def getLogger(): ...\n"),
        ("app/__init__.py", ""),
        (
            "app/a.py",
            "import $1logging\nlog = logging.$2getLogger()\n$3print($4len(\"a\"))\n",
        ),
    ]);
    for n in 1..=4 {
        assert!(read.name(n)[0].answer.outside, "${n}: {:?}", read.name(n)[0].answer);
    }
}

#[test]
fn code_with_comments_inside_brackets_is_read() {
    leads(&[(
        "a.py",
        "def f(^1status):
    return (
        # Not there.
        $1status == 404
        or (
            # Not allowed.
            $1status == 403
        )
    )
",
    )]);
}

#[test]
fn an_outline_has_whats_declared() {
    let files = [(
        "a.py",
        "MOST = 3
Handler = Callable[[str], None]
count = 0

class Row(Base):
    size = 1

    @overload
    def get(self, a: int) -> int: ...
    @overload
    def get(self, a: str) -> str: ...
    def get(self, a):
        def inner():
            pass
        return inner()

def go():
    MOST = 4
",
    )];
    assert_eq!(
        outline(&files, "a.py"),
        [
            "const MOST 1-1",
            "alias Handler 2-2",
            "class Row 5-15",
            "function Row.get 12-15",
            "function Row.get.inner 13-14",
            "function go 17-18",
        ]
    );
    let tests = outline(&[("tests/test_a.py", "def test_go():\n    pass\n")], "tests/test_a.py");
    assert_eq!(tests, ["*function test_go 1-2"]);
}

#[test]
fn a_list_is_of_what_goes_in_it() {
    leads(&[(
        "a.py",
        "class Row:
    def ^1draw(self): pass

rows = []
row = Row()
rows.append(row)
rows[0].$1draw()
for each in rows:
    each.$1draw()
",
    )]);
}

#[test]
fn a_class_has_others_stand_in_for_its_methods() {
    let read = read(&[(
        "a.py",
        "class Base:
    def draw(self): ...
class A(Base):
    def draw(self): pass
class B(A):
    def draw(self): pass
",
    )]);
    assert_eq!(filled(&read), ["2 draw: 4", "4 draw: 6"]);
}
