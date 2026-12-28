//! The tests a text holds, found by reading it: their names as the test
//! runner says them within the file, and the lines they span.

use std::path::Path;

// ========================================================================
// Constants
// ========================================================================

/// How the names of Go's tests start.
const GO_TESTS: [&str; 3] = ["Test", "Example", "Fuzz"];

/// The attributes that make many tests of one function.
const MANY_TESTS: [&str; 3] = ["rstest", "test_case", "test_matrix"];

/// What opens and closes a Python string over several lines.
const PYTHON_BLOCKS: [&str; 2] = ["\"\"\"", "'''"];

// ========================================================================
// Data Structures
// ========================================================================

/// A test found in a text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found {
    /// Its first line, from 1: what is written over it to make it a test.
    pub first: u32,
    /// Its last line.
    pub last: u32,
    /// The line that names it.
    pub line: u32,
    /// Whether it stands for several tests, each named under it.
    pub many: bool,
    /// Its name within the file.
    pub name: String,
}

/// What a file of tests is written in.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Language {
    /// Go, tested with `go test`.
    Go,
    /// Python, tested with pytest.
    Python,
    /// Rust, tested with `cargo test`.
    Rust,
}

/// A module declared in a Rust text and written in a file of its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Declared {
    /// Its name.
    pub(crate) name: String,
    /// Whether the text says which file it is in.
    pub(crate) placed: bool,
}

/// What a Rust text holds.
#[derive(Debug, Default)]
pub(crate) struct RustText {
    /// The modules in files of their own, declared at its top level.
    pub(crate) modules: Vec<Declared>,
    /// Its tests.
    pub(crate) tests: Vec<Found>,
}

/// What a brace opened, in Rust.
enum Scope {
    /// Anything not told apart.
    Block,
    /// A module.
    Module(String),
    /// The test found at an index.
    Test(usize),
}

/// What the attributes over the item being read say of it.
#[derive(Default)]
struct Attributes {
    /// The line of the first one.
    first: Option<u32>,
    /// Whether they make several tests of one function.
    many: bool,
    /// Whether they say which file a module is in.
    placed: bool,
    /// Whether they make a function a test.
    test: bool,
}

/// One word or mark of a Rust text and its line.
struct Token<'a> {
    line: u32,
    text: &'a str,
}

/// Reads the words and marks of a Rust text, past comments and strings.
struct Tokens<'a> {
    at: usize,
    line: u32,
    text: &'a str,
}

// ========================================================================
// Attributes
// ========================================================================

impl Attributes {
    /// Take in the attribute at `line` made of `words`, its marks left out.
    fn add(&mut self, line: u32, words: &[&str], path: &[&str]) {
        self.first.get_or_insert(line);
        let Some(name) = path.last() else {
            return;
        };
        let many = MANY_TESTS.contains(name);
        self.many |= many;
        self.test |= many || *name == "test" || words.first() == Some(&"wasm_bindgen_test");
        self.placed |= *path == ["path"];
    }
}

// ========================================================================
// Found
// ========================================================================

impl Found {
    /// Whether the cursor on `line`, from 1, is in it.
    pub fn holds(&self, line: u32) -> bool {
        (self.first..=self.last).contains(&line)
    }
}

// ========================================================================
// Language
// ========================================================================

impl Language {
    /// What the file at `path` is written in, where its tests can be run.
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            "go" => Some(Self::Go),
            "py" => Some(Self::Python),
            "rs" => Some(Self::Rust),
            _ => None,
        }
    }

    /// The tests `text` holds, in the order it holds them.
    pub fn tests_in(self, text: &str) -> Vec<Found> {
        match self {
            Self::Go => go_tests(text),
            Self::Python => python_tests(text),
            Self::Rust => rust_text(text).tests,
        }
    }

    /// The test around `line`, from 1, of `text`.
    pub fn test_at(self, text: &str, line: u32) -> Option<Found> {
        self.tests_in(text)
            .into_iter()
            .rfind(|found| found.holds(line))
    }
}

// ========================================================================
// Tokens
// ========================================================================

impl<'a> Tokens<'a> {
    /// The char `ahead` chars on.
    fn peek(&self, ahead: usize) -> Option<char> {
        self.text[self.at..].chars().nth(ahead)
    }

    /// Whether what follows starts with `start`.
    fn is_at(&self, start: &str) -> bool {
        self.text[self.at..].starts_with(start)
    }

    /// Step over the next `bytes` bytes, counting their lines.
    fn skip(&mut self, bytes: usize) {
        let end = (self.at + bytes).min(self.text.len());
        let lines = self.text.as_bytes()[self.at..end]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        self.line += lines as u32;
        self.at = end;
    }

    /// Step past the next `end`, or to the end of the text.
    fn skip_past(&mut self, end: &str) {
        let left = &self.text[self.at..];
        self.skip(left.find(end).map_or(left.len(), |found| found + end.len()));
    }

    /// Step over a comment that opens here, one inside it included.
    fn skip_block_comment(&mut self) {
        let mut depth = 0;
        while self.at < self.text.len() {
            if self.is_at("/*") {
                depth += 1;
                self.skip(2);
            } else if self.is_at("*/") {
                depth -= 1;
                self.skip(2);
                if depth == 0 {
                    return;
                }
            } else {
                self.skip(self.peek(0).map_or(1, char::len_utf8));
            }
        }
    }

    /// Step over the string whose quote is next.
    fn skip_string(&mut self) {
        self.skip(1);
        while let Some(next) = self.peek(0) {
            self.skip(next.len_utf8());
            match next {
                '\\' => self.skip(self.peek(0).map_or(1, char::len_utf8)),
                '"' => return,
                _ => {}
            }
        }
    }

    /// Step over a raw string's text, its `r` already read. `false` where
    /// none follows.
    fn skip_raw_string(&mut self) -> bool {
        let left = &self.text[self.at..];
        let hashes = left.len() - left.trim_start_matches('#').len();
        if !left[hashes..].starts_with('"') {
            return false;
        }
        self.skip(hashes + 1);
        self.skip_past(&format!("\"{}", "#".repeat(hashes)));
        true
    }

    /// Step over a character, or a lifetime's quote.
    fn skip_quote(&mut self) {
        match (self.peek(1), self.peek(2)) {
            (Some('\\'), Some(escaped)) => {
                self.skip(2 + escaped.len_utf8());
                self.skip_past("'");
            }
            (Some(held), Some('\'')) => self.skip(2 + held.len_utf8()),
            _ => self.skip(1),
        }
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let next = self.peek(0)?;
            if next.is_whitespace() {
                self.skip(next.len_utf8());
            } else if self.is_at("//") {
                self.skip_past("\n");
            } else if self.is_at("/*") {
                self.skip_block_comment();
            } else if next == '"' {
                self.skip_string();
            } else if next == '\'' {
                self.skip_quote();
            } else if next.is_alphanumeric() || next == '_' {
                let (from, line) = (self.at, self.line);
                let left = &self.text[from..];
                let is_word = |c: char| c.is_alphanumeric() || c == '_';
                let end = left.find(|c| !is_word(c)).unwrap_or(left.len());
                self.skip(end);
                let text = &self.text[from..self.at];
                if text.ends_with('r') && text.len() <= 2 && self.skip_raw_string() {
                    continue;
                }
                return Some(Token { line, text });
            } else {
                let (from, line) = (self.at, self.line);
                self.skip(next.len_utf8());
                return Some(Token {
                    line,
                    text: &self.text[from..self.at],
                });
            }
        }
    }
}

// ========================================================================
// Rust
// ========================================================================

/// What the Rust text `text` holds.
pub(crate) fn rust_text(text: &str) -> RustText {
    let tokens = Tokens {
        at: 0,
        line: 1,
        text,
    };
    let tokens: Vec<Token<'_>> = tokens.collect();
    let word = |at: usize| tokens.get(at).map_or("", |token| token.text);
    let mut read = RustText::default();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut over = Attributes::default();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        match token.text {
            "#" if word(at + 1) == "[" || word(at + 2) == "[" => {
                let end = closing(&tokens, at + 1);
                let words: Vec<&str> = tokens[at..end]
                    .iter()
                    .map(|token| token.text)
                    .filter(|text| text.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
                    .collect();
                let path: Vec<&str> = tokens[at..end]
                    .iter()
                    .map(|token| token.text)
                    .skip_while(|text| matches!(*text, "#" | "["))
                    .take_while(|text| !matches!(*text, "(" | "=" | "]"))
                    .filter(|text| *text != ":")
                    .collect();
                // One with a bang is of what it is in, not of what follows.
                if word(at + 1) == "[" {
                    over.add(token.line, &words, &path);
                }
                at = end;
            }
            "mod" if is_name(word(at + 1)) && word(at + 2) == "{" => {
                scopes.push(Scope::Module(word(at + 1).to_string()));
                over = Attributes::default();
                at += 2;
            }
            "mod" if is_name(word(at + 1)) && word(at + 2) == ";" => {
                if scopes.is_empty() {
                    read.modules.push(Declared {
                        name: word(at + 1).to_string(),
                        placed: over.placed,
                    });
                }
                over = Attributes::default();
                at += 2;
            }
            "fn" if is_name(word(at + 1)) => {
                let body = body(&tokens, at + 2);
                let attributes = std::mem::take(&mut over);
                let scope = match attributes.test {
                    true => {
                        let within = scopes.iter().filter_map(|scope| match scope {
                            Scope::Module(name) => Some(name.as_str()),
                            Scope::Block | Scope::Test(_) => None,
                        });
                        let name: Vec<&str> = within.chain([word(at + 1)]).collect();
                        read.tests.push(Found {
                            first: attributes.first.unwrap_or(token.line),
                            last: u32::MAX,
                            line: tokens[at + 1].line,
                            many: attributes.many,
                            name: name.join("::"),
                        });
                        Scope::Test(read.tests.len() - 1)
                    }
                    false => Scope::Block,
                };
                if word(body) == "{" {
                    scopes.push(scope);
                }
                at = body;
            }
            "{" => {
                scopes.push(Scope::Block);
                over = Attributes::default();
            }
            "}" => {
                if let Some(Scope::Test(test)) = scopes.pop() {
                    read.tests[test].last = token.line;
                }
                over = Attributes::default();
            }
            ";" => over = Attributes::default(),
            _ => {}
        }
        at += 1;
    }
    read
}

/// Whether `text` can name something.
fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// Where the bracket opened at or after `from` closes.
fn closing(tokens: &[Token<'_>], from: usize) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(from) {
        match token.text {
            "[" => depth += 1,
            "]" if depth == 1 => return at,
            "]" => depth -= 1,
            _ => {}
        }
    }
    tokens.len()
}

/// Where the function whose name ends before `from` opens its body, or
/// ends without one.
fn body(tokens: &[Token<'_>], from: usize) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(from) {
        match token.text {
            "(" | "[" => depth += 1,
            ")" | "]" => depth -= 1,
            "{" | ";" if depth == 0 => return at,
            _ => {}
        }
    }
    tokens.len()
}

// ========================================================================
// Go and Python
// ========================================================================

/// The tests of the Go text `text`.
fn go_tests(text: &str) -> Vec<Found> {
    let mut tests: Vec<Found> = Vec::new();
    let mut open = false;
    for (line, text) in (1..).zip(text.lines()) {
        if let Some(rest) = text.strip_prefix("func ") {
            let name = rest.split('(').next().unwrap_or_default().trim();
            open = GO_TESTS.iter().any(|start| name.starts_with(start)) && name != "TestMain";
            if open {
                // One written on a single line closes there.
                let closed = text.trim_end().ends_with('}');
                tests.push(Found {
                    first: line,
                    last: if closed { line } else { u32::MAX },
                    line,
                    many: false,
                    name: name.to_string(),
                });
                open = !closed;
            }
        } else if open && text.starts_with('}') {
            open = false;
            if let Some(test) = tests.last_mut() {
                test.last = line;
            }
        }
    }
    tests
}

/// The tests of the Python text `text`, each with the classes it is in.
fn python_tests(text: &str) -> Vec<Found> {
    let mut tests: Vec<Found> = Vec::new();
    // What the line is inside of: how far in it starts, the class's name,
    // and the test there.
    let mut within: Vec<(usize, Option<String>, Option<usize>)> = Vec::new();
    let mut decorated = None;
    let mut string: Option<&str> = None;
    let mut written = 0;
    for (line, text) in (1..).zip(text.lines()) {
        let code = text.trim_start();
        let was_string = string;
        for block in PYTHON_BLOCKS {
            if string.is_none_or(|open| open == block) && code.matches(block).count() % 2 == 1 {
                string = match string {
                    Some(_) => None,
                    None => Some(block),
                };
                break;
            }
        }
        if was_string.is_some() || code.is_empty() || code.starts_with('#') {
            if was_string.is_some() {
                written = line;
            }
            continue;
        }
        let indent = text.len() - code.len();
        // A line that only closes what a signature opened ends nothing.
        let ends = !code.starts_with([')', ']', '}']);
        while ends && within.last().is_some_and(|(at, _, _)| *at >= indent) {
            if let Some((_, _, Some(test))) = within.pop() {
                tests[test].last = written;
            }
        }
        written = line;
        if code.starts_with('@') {
            decorated.get_or_insert(line);
            continue;
        }
        let code = code.strip_prefix("async ").unwrap_or(code);
        let named = |start: &str| {
            let name = code.strip_prefix(start)?.split(['(', ':']).next()?;
            Some(name.trim().to_string())
        };
        if let Some(class) = named("class ") {
            decorated = None;
            within.push((indent, Some(class), None));
        } else if let Some(name) = named("def ") {
            let first = decorated.take().unwrap_or(line);
            let classes: Option<Vec<&str>> = within
                .iter()
                .map(|(_, class, _)| class.as_deref())
                .collect();
            let test = classes.filter(|_| name.starts_with("test")).map(|path| {
                let name: Vec<&str> = path.into_iter().chain([name.as_str()]).collect();
                tests.push(Found {
                    first,
                    last: u32::MAX,
                    line,
                    many: false,
                    name: name.join("::"),
                });
                tests.len() - 1
            });
            within.push((indent, None, test));
        }
    }
    tests
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// The names and lines of the tests in `text`.
    fn found(language: Language, text: &str) -> Vec<(String, u32, u32, u32)> {
        language
            .tests_in(text)
            .into_iter()
            .map(|test| (test.name, test.first, test.line, test.last))
            .collect()
    }

    #[test]
    fn test_rust_tests_carry_their_modules_and_not_what_only_looks_like_one() {
        let text = r####"
fn plain() { let s = "mod no { #[test] fn in_string() {} }"; }
// #[test] fn in_comment() {}
/* #[test] /* deeper */ fn in_block() {} */
const RAW: &str = r##"#[test] fn in_raw() { "##;
const QUOTE: char = '"';
fn life<'a>(x: &'a [u8; 3]) -> &'a [u8] { x }

mod outer {
    mod tests {
        #[tokio::test(flavor = "multi_thread")]
        // Why it is.
        pub(crate) async fn test_two() {
            fn helper() { nested(); }
            assert!('{' != '\'');
        }

        #[test]
        #[should_panic]
        fn test_three() {}
    }

    #[rstest]
    #[case(1)]
    fn test_cases(#[case] n: u8) {}
}

#[cfg(test)]
fn no_test() {}

#[test]
fn test_top() {
"####;
        assert_eq!(
            found(Language::Rust, text),
            [
                ("outer::tests::test_two".to_string(), 11, 13, 16),
                ("outer::tests::test_three".to_string(), 18, 20, 20),
                ("outer::test_cases".to_string(), 23, 25, 25),
                ("test_top".to_string(), 31, 32, u32::MAX),
            ]
        );
        let many = Language::Rust.test_at(text, 24).expect("on its attribute");
        assert!(many.many);
        assert_eq!(
            Language::Rust.test_at(text, 14).map(|test| test.line),
            Some(13)
        );
        assert_eq!(Language::Rust.test_at(text, 29), None);
    }

    #[test]
    fn test_modules_in_files_of_their_own_say_whether_their_place_is_given() {
        let text = "mod plain;\n#[path = \"else.rs\"]\npub mod placed;\nmod here { mod deep; }\n";
        let declared: Vec<(String, bool)> = rust_text(text)
            .modules
            .into_iter()
            .map(|module| (module.name, module.placed))
            .collect();
        assert_eq!(
            declared,
            [("plain".to_string(), false), ("placed".to_string(), true)]
        );
    }

    #[test]
    fn test_python_tests_carry_their_classes_and_end_where_they_dedent() {
        let text = "\
class TestA:
    x = 1

    @mark(
        1,
    )
    def test_b(
        self,
    ):
        '''
def test_quoted():
        '''
        def test_inner(): pass

    async def test_c(self): pass

def test_d():
    pass

def other():
    pass
";
        assert_eq!(
            found(Language::Python, text),
            [
                ("TestA::test_b".to_string(), 4, 7, 13),
                ("TestA::test_c".to_string(), 15, 15, 15),
                ("test_d".to_string(), 17, 17, 18),
            ]
        );
    }

    #[test]
    fn test_go_tests_are_the_functions_named_for_it() {
        let text = "func helper() {\n}\n\nfunc TestA(t *testing.T) {\n\tif x {\n\t}\n}\nfunc TestMain(m *testing.M) {\n}\nfunc TestB(t *testing.T) {}\n";
        assert_eq!(
            found(Language::Go, text),
            [
                ("TestA".to_string(), 4, 4, 7),
                ("TestB".to_string(), 10, 10, 10),
            ]
        );
    }
}
