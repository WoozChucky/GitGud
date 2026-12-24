//! Texts made to break a reader: none may panic, hang or grow without limit.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::{Duration, Instant};

use gud_markdown::{parse, Block, Breaks, Document, Inline};

const LENGTH: usize = 256 * 1024;

/// Counts the memory each thread holds, to find the most it needed.
struct Counting;

thread_local! {
    static HELD: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}

fn count(bytes: isize) {
    // Gone while a thread ends.
    let _ = HELD.try_with(|held| {
        let now = held.get().0 + bytes;
        held.set((now, held.get().1.max(now)));
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(memory, layout) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

/// The most memory something needs on the way, in MiB.
fn most_memory<T>(work: impl FnOnce() -> T) -> (T, isize) {
    let before = HELD.get().0;
    HELD.set((before, before));
    let result = work();
    (result, (HELD.get().1 - before) >> 20)
}

/// As many times as fit. Without optimizing a quarter is enough: what takes
/// more than its share of time still does.
fn repeat(part: &str) -> String {
    let length = if cfg!(debug_assertions) { LENGTH / 4 } else { LENGTH };
    part.repeat(length / part.len())
}

/// `open` as often as fits with as many `close` behind it.
fn nested(open: &str, middle: &str, close: &str) -> String {
    let times = (LENGTH - middle.len()) / (open.len() + close.len());
    format!("{}{middle}{}", open.repeat(times), close.repeat(times))
}

fn hostile() -> Vec<(String, String)> {
    let mut texts: Vec<(String, String)> = [
        ">",
        "> ",
        "> a\n>",
        "- ",
        "1. ",
        "- a\n",
        "- a\n\n",
        "-\n",
        "#",
        "# a\n",
        "=\n",
        "a\n=\n",
        "---\n",
        "\t",
        " ",
        "\n",
        "\r",
        "\0",
        "\\",
        "\\\n",
        "*",
        "*a ",
        "**a",
        "*a_ ",
        "_a*b",
        "a**b",
        "***a*",
        "~",
        "~~",
        "~a",
        "~~a ",
        "`",
        "`a",
        "```\n",
        "~~~a\n",
        "[",
        "]",
        "[a](",
        "[a](<b",
        "[a](b \"",
        "[a]",
        "[a][b]",
        "[a]: b\n",
        "[a]:\n",
        "![",
        "![a](",
        "![a](https://x.test/b)",
        "[![a](https://x.test/b)](https://x.test/c)",
        "[a](https://x.test/b)",
        "<",
        "<a ",
        "<a b=\"",
        "<a>",
        "</a>",
        "<b>",
        "<b>\n",
        "<br>",
        "<br>\n\n",
        "<div>",
        "<div>\n\n",
        "<div>\n",
        "<summary>",
        "<summary>a</summary>",
        "<summary>a</summary>\n\n",
        "<!--",
        "<!-- a -->",
        "<!-- a -->\n\n",
        "<!",
        "<!A ",
        "<?",
        "<![CDATA[",
        "<script>",
        "<script>\n",
        "<foo>\n\n",
        "<img src=https://x.test/a>",
        "<img src=https://x.test/a>\n\n",
        "<a href=https://x.test/a>b</a>\n\n",
        "<p>*a*\n\n",
        "http://",
        "https://a",
        "https://a ",
        "[https://a ",
        "[ https://a&amp;)",
        "www.",
        "www.a",
        "www.a ",
        "[www.a.",
        "a.",
        "a@",
        "a@b.c",
        "a@b.c ",
        "&",
        "&amp;",
        "&#",
        "&#0;",
        "&a;",
        "|",
        "|a",
        "|\n",
        "|-",
        "|-\n",
        "a|b\n-|-\n",
        "- [ ] ",
        "- [x] a\n",
        "\u{e9}",
        "\u{1f600}",
        "\u{202e}",
        "\u{feff}",
        "- <b>\nx\n",
        "- <b>\n",
        "- a\n<b>\n",
        "> - a\n> <b>\n",
        "- a\n<b>\n\n",
        "a\n<b>\n===\n",
        "[a]: b\n<b>\n\n",
        "[a]: b\n---\n",
        "[a]: b\n|a|\n|-|\n",
        "[a]: b\n|a|\n|-|\n\n",
        "- |a|\n  |-|\n",
        "[a][ ]",
        "~~a ~",
        "~~a ~b~~ ",
        "~a ~~b ",
        "~a~**\"b\"**",
        "~**\"",
        "**https://a**(",
        "**https://a_(b)*",
        "<b c=\"<d>\">",
        "<b c=\"<div>",
        "- ```\n",
        "- [ ] \na\n",
        "\u{e000}",
        "\u{e000}<b>\n",
        "[https://a\\_b",
        "[https://a&amp;b ",
        "~~[https://a/~b ~5~~ ",
        "_https://a/_b ",
        "[https://a/_b_] ",
        "[https://a/b][",
        "[www.a[b][",
        "[www.a [b] ",
        "[a https://a/b][c](https://a) ",
        "[https://a/>",
        "[www.a/_b_",
        "[www.a]",
        "<b>www.a/_b ",
        "*[https://a/*b ",
        "[\\\"www.a",
        "<!--- a --->",
        "a <!--- b ",
        "a <!-- b\n",
        "- a\n   <!-- b -->\n   c\n",
        "- a \n  <?b?>\n",
        "<?b?>\n",
        "*https://a/_b*c_ ",
        "![a\n<b>\nb\n",
        "~a~**\"b\"**![~a~**\"b\"**](https://x.test/a)",
    ]
    .iter()
    .map(|part| (format!("{part:?} over and over"), repeat(part)))
    .collect();
    let half = LENGTH / 2;
    let columns = LENGTH / 8;
    let more = [
        ("lists in a line, then blank lines", format!("{}a{}", "- ".repeat(half / 2), "\n".repeat(half))),
        ("quotes in a line, then lines", format!("{}a\n{}", "> ".repeat(half / 2), "b\n".repeat(half / 2))),
        ("lists that go in", (0..700).map(|depth| format!("{}- a\n", " ".repeat(depth * 2 % 700))).collect()),
        ("marks within marks", nested("**a *b ", "c", "c* d** ")),
        ("stars around a letter", nested("*", "a", "*")),
        ("stars around letters", nested("*", "a", "*b")),
        ("strokes around a letter", nested("~~ ~", "a", "~ ~~")),
        ("marks around an address", nested("**", "https://a", "**(b")),
        ("marks of every length", (1..500).map(|length| format!("{}a ", "*".repeat(length))).collect()),
        ("marks of every length, then closed", {
            let open: String = (1..400).map(|length| format!("{}a ", "*".repeat(length))).collect();
            format!("{open}{}", "a_ ".repeat(LENGTH / 6))
        }),
        ("an address with many marks", format!("**a https://a{}", "*b_c".repeat(LENGTH / 4 - 10))),
        ("addresses in open marks", format!("**a {}", "https://a*b_c ".repeat(LENGTH / 14 - 1))),
        ("links within links", nested("[", "a", "](https://x.test)")),
        ("pictures within pictures", nested("![", "a", "](https://x.test)")),
        ("tags within tags", nested("<div ", "", ">")),
        ("closed tags within tags", nested("<div>\n<b", "", ">")),
        ("brackets in an address", format!("https://x.test/{}{}", "(".repeat(half - 20), ")".repeat(half))),
        ("marks around an address in brackets", format!("[{}", nested("*a ", "https://a/_b_*", "c* "))),
        (
            "an address that closes every bracket",
            format!("{}https://a/{}", "[a ".repeat(LENGTH / 5 - 4), "]_".repeat(LENGTH / 5 - 4)),
        ),
        ("one address with many signs", format!("[https://a/{}", ">_".repeat(half - 20))),
        ("a comment without an end", format!("a <!-- {}", "<!--- b ".repeat(LENGTH / 8 - 1))),
        ("one long address", format!("[https://x.test/{}", "&amp;".repeat(LENGTH / 5 - 4))),
        ("an address of entities", format!("https://x.test/{}", "&copy;a".repeat(LENGTH / 7 - 4))),
        ("code of every length", (1..700).map(|ticks| format!("a{}", "`".repeat(ticks))).collect()),
        (
            "a picture with code of every length",
            format!(
                "![{}](https://x.test/)",
                (1..700).map(|ticks| format!("a{}", "`".repeat(ticks))).collect::<String>()
            ),
        ),
        (
            "a wide table",
            format!("{}\n{}\n{}", "|a".repeat(columns), "|-".repeat(columns), "|\n".repeat(columns)),
        ),
        (
            "a wide table in HTML",
            format!("<b>\n{}\n{}\n{}", "|a".repeat(columns), "|-".repeat(columns), "a\n".repeat(columns)),
        ),
        (
            "a long address used often",
            format!("[a]: https://x.test/{}\n\n{}", "b".repeat(half), "[a]".repeat(half / 3 - 20)),
        ),
        (
            "a long address used in HTML",
            format!(
                "[a]: https://x.test/{}\n\n{}",
                "b".repeat(1000),
                "<p>[a][a]</p>\n\n".repeat(LENGTH / 17)
            ),
        ),
        (
            "all signs in use",
            ('\u{e000}'..'\u{f8ff}').map(|sign| format!("{sign}~~a ~b~~\n- a\n<b>\n")).collect(),
        ),
        ("items that go in, each only a tag", {
            let item = |depth: usize| format!("{}- <b>\n<b>\n", " ".repeat(depth * 2 % 600));
            (0..800).map(item).collect()
        }),
        (
            "many addresses, each used",
            (0..8000).map(|n| format!("[{n}]: https://x.test/\n[{n}]\n\n")).collect(),
        ),
    ];
    texts.extend(more.map(|(name, text)| (name.to_owned(), text)));
    texts
}

/// Checks that drawing is safe, and counts what there is to draw.
fn measure(document: &Document) -> (usize, usize) {
    fn line(inlines: &[Inline], depth: usize, count: &mut usize) -> usize {
        *count += inlines.len();
        let inner = inlines.iter().map(|inline| match inline {
            Inline::Strong(inner) | Inline::Emphasis(inner) | Inline::Strike(inner) => {
                line(inner, depth + 1, count)
            }
            Inline::Link { label, .. } => line(label, depth + 1, count),
            _ => depth,
        });
        inner.max().unwrap_or(depth)
    }
    fn blocks(all: &[Block], depth: usize, count: &mut usize) -> usize {
        *count += all.len();
        let inner = all.iter().map(|block| match block {
            Block::Heading(inner) | Block::Paragraph(inner) => line(inner, depth, count),
            Block::Quote(inner) => blocks(inner, depth + 1, count),
            Block::List { items, .. } => {
                items.iter().map(|item| blocks(item, depth + 1, count)).max().unwrap_or(depth)
            }
            Block::Table { header, rows } => {
                *count += header.len() + rows.iter().map(Vec::len).sum::<usize>();
                header
                    .iter()
                    .chain(rows.iter().flatten())
                    .map(|cell| line(cell, depth, count))
                    .max()
                    .unwrap_or(depth)
            }
            Block::Code(_) | Block::Rule => depth,
        });
        inner.max().unwrap_or(depth)
    }
    let mut count = 0;
    (blocks(&document.blocks, 0, &mut count), count)
}

#[test]
fn hostile_texts_are_read_in_time_and_within_limits() {
    let texts = hostile();
    let read = |(name, text): &(String, String)| {
        assert!(text.len() <= LENGTH + 100, "{name}: {}", text.len());
        let start = Instant::now();
        let (document, memory) = most_memory(|| parse(text, Breaks::Kept));
        let time = start.elapsed();
        let (depth, count) = measure(&document);
        assert!(depth <= 100, "{name}: {depth} deep");
        // A bare address counts once and is a link and its label.
        assert!(count <= 200_000, "{name}: {count} parts");
        (time, memory, count, document.shortened, name.clone())
    };
    let mut found: Vec<_> = std::thread::scope(|scope| {
        let lanes = (0..4).map(|lane| texts.iter().skip(lane).step_by(4));
        let lanes: Vec<_> = lanes.map(|texts| scope.spawn(|| texts.map(read).collect::<Vec<_>>())).collect();
        lanes.into_iter().flat_map(|lane| lane.join().unwrap()).collect()
    });
    println!("time, MiB, parts, shortened");
    found.sort_by_key(|one| std::cmp::Reverse(one.0));
    found[..8].iter().for_each(|one| println!("{one:?}"));
    found.sort_by_key(|one| std::cmp::Reverse(one.1));
    found[..4].iter().for_each(|one| println!("{one:?}"));
    // Seconds only because tests are not optimized and run side by side.
    assert!(found.iter().all(|one| one.0 < Duration::from_secs(10)), "too slow");
    assert!(found.iter().all(|one| one.1 < 400), "too much memory");
}

#[test]
fn ten_thousand_quotes_are_shown_shortened() {
    for (text, inside) in [
        (format!("{}deep\n\nafter", ">".repeat(10_000)), "deep"),
        (format!("{}deep{}\n\nafter", "**a *b ".repeat(5000), " c* d**".repeat(5000)), "deep"),
    ] {
        let document = parse(&text, Breaks::Kept);
        assert!(document.shortened);
        assert_eq!(measure(&document).0, 100);
        assert!(format!("{document:?}").contains(inside), "what is too deep is still there as text");
        assert_eq!(document.blocks.last(), Some(&Block::Paragraph(vec![Inline::Text("after".into())])));
    }
    let fine = format!("{}deep", ">".repeat(100));
    assert!(!parse(&fine, Breaks::Kept).shortened);
}

#[test]
fn five_megabytes_are_shown_shortened() {
    let line = "A *line* of text with a [link](https://x.test/) in it.\n\n";
    let whole = line.repeat(5 * 1024 * 1024 / line.len());
    let start = Instant::now();
    let document = parse(&whole, Breaks::Kept);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(document.shortened);
    assert_eq!(document.blocks.len(), LENGTH / line.len());
    // Cut at the end of a line, so nothing is half there.
    assert_eq!(document.blocks.first(), document.blocks.last());

    // Without lines, it is cut between two letters.
    let document = parse(&"\u{1f600}".repeat(LENGTH), Breaks::Kept);
    assert_eq!(document.blocks, [Block::Paragraph(vec![Inline::Text("\u{1f600}".repeat(LENGTH / 4))])]);
    // An answer that is fenced as a whole still is when it is too long.
    let document = parse(&format!("```md\n{whole}\n```"), Breaks::Kept);
    assert_eq!((document.shortened, document.blocks.len()), (true, LENGTH / line.len()));
    assert!(!parse(&"a".repeat(LENGTH), Breaks::Kept).shortened);
}

#[test]
fn deep_texts_need_little_stack() {
    let deep = hostile().into_iter().filter(|(name, _)| name.contains("within") || name.contains(" in "));
    let texts: Vec<_> = deep.chain([(String::new(), ">".repeat(LENGTH))]).collect();
    assert!(texts.len() > 8);
    let reader = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || {
        for (_, text) in texts {
            let document = parse(&text, Breaks::Kept);
            assert_eq!(document.clone(), document);
        }
    });
    reader.unwrap().join().unwrap();
}

fn links(document: &Document) -> Vec<String> {
    let mut found = Vec::new();
    let shown = format!("{document:?}");
    for part in shown.split("Link { url: \"").skip(1) {
        found.push(part.split('"').next().unwrap().to_owned());
    }
    found
}

#[test]
fn no_address_leads_anywhere_but_to_the_web() {
    let addresses = [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "java&#115;cript:alert(1)",
        "java&#x73;cript:x",
        "&#106;avascript:x",
        "java&Tab;script:x",
        "java&NewLine;script:x",
        "java\u{1}script:x",
        "\u{1}javascript:x",
        "java\\script:x",
        "data:text/html,x",
        "DATA:text/html;base64,AA",
        "file:///c:/windows",
        "FILE://server/share",
        r"\\server\share",
        r"\\\\server\\share",
        "//server/share",
        "&#92;&#92;server&#92;share",
        r"C:\Windows\System32\calc.exe",
        "c:/windows",
        "mailto:a@b.test",
        "ftp://x.test",
        "vbscript:x",
        "ms-settings:x",
        "search-ms:query=x",
        "tel:1",
        "ssh://x.test",
        "https:x.test",
        "https:/x.test",
        r"https:\\x.test",
        "ht&#9;tps://x.test",
        "ht\u{0}tps://x.test",
        "&#0;https://x.test",
        "http&#115&#59;://x.test",
        "http\u{17f}://x.test",
        "view-source:https://x.test",
        "javascript://https://x.test",
        "blob:https://x.test",
        "#https://x.test",
        "a/https://x.test",
        "?https://x.test",
    ];
    for address in addresses {
        for text in [
            format!("[a]({address})"),
            format!("[a](<{address}>)"),
            format!("![a]({address})"),
            format!("[![a]({address})]({address})"),
            format!("[a]\n\n[a]: {address}"),
            format!("<{address}>"),
            format!("<a href=\"{address}\">a</a>"),
            format!("<p><a href='{address}'>a</a><img src=\"{address}\" alt=a></p>"),
            format!("<div>\n<a href={address}>a</a>\n<img src={address}>"),
        ] {
            for link in links(&parse(&text, Breaks::Kept)) {
                // Some hold a web address, which is found in the text.
                assert!(
                    link.starts_with("https://x.test") && address.contains("https://x.test"),
                    "{text:?} gives {link}"
                );
            }
        }
        let markdown = format!("[a](<{address}>) ![b](<{address}>)");
        assert_eq!(links(&parse(&markdown, Breaks::Kept)), [""; 0], "{address}");
    }
}

#[test]
fn random_texts_keep_every_promise() {
    let parts = [
        "a",
        " ",
        "  \n",
        "\n",
        "\n\n",
        "**",
        "*",
        "_",
        "~~",
        "`",
        "```\n",
        "\n- ",
        "  - ",
        "\n1. ",
        "> ",
        "# ",
        "\n---\n",
        "|",
        "\n|-|-|\n",
        "\\",
        "&amp;",
        "&#58;",
        "<b>",
        "</b>",
        "<br>",
        "<p ",
        "\n<div>\n",
        "</details>",
        "<summary>s</summary>",
        "<!--",
        "-->",
        "<img src=\"",
        "https://x.test/a",
        "javascript:x",
        "\" alt=\"p\">",
        "<a href=\"",
        "\">",
        "</a>",
        "www.x.test",
        "a@b.test",
        "[",
        "](",
        ")",
        "![",
        "]",
        "[a]: ",
        "[x] ",
        "\t",
        "\u{0}",
        "\r",
        "\u{e9}",
        "\u{1f600}",
        "\u{feff}",
        "\u{202e}",
        "\u{a0}",
        "~",
        "\n<foo>\n",
        "\n- <br>\n",
        "<foo a=\"b <b> c\">",
        "<foo a=\"<p>\">",
        "\n[a]: https://x.test/a\n",
        "\u{e000}",
        "![a\n<b>\n",
        "~~b ~",
        "~a~**\"b\"**",
        "](https://x.test/a)",
        "https://x.test/_a_",
        "[https://x.test/_a_>b]",
        "<b>www.x.test/_a_",
        "<!--- a --->",
        "\n   <!-- a -->\n   b",
    ];
    let mut next = numbers();
    // In these, one change made to read them right gets in the way of another.
    let mut texts = vec![
        "a<p )~~b ~\n- <br>\n</b>  \n```\n\n1. a)~a~**\"b\"**\n\n])~~b ~~~```\n~a~**\"b\"****".to_owned(),
        "https://x.test/_a_~~<foo a=\"b <b> c\">\n<foo>\n]  -   - ~a~**\"b\"**~> \u{0}~~b ~~~ <img src=\"\n- \n- ~~b ~)".to_owned(),
    ];
    texts.extend((0..20_000).map(|_| (0..next(24)).map(|_| parts[next(parts.len())]).collect()));
    for text in texts {
        let document = parse(&text, if next(2) == 0 { Breaks::Kept } else { Breaks::Joined });
        assert!(!document.shortened, "{text:?}");
        check(&document.blocks, &text);
        for link in links(&document) {
            assert!(link.starts_with("https://") || link.starts_with("http://"), "{text:?} gives {link}");
        }
        // What was put into the text to read it like the web interface.
        let shown = format!("{:?}", document.blocks);
        for sign in ('\u{e000}'..'\u{e040}').map(|sign| sign.escape_unicode().to_string()) {
            let known = sign == r"\u{e000}" && text.contains('\u{e000}');
            assert!(known || !shown.contains(&sign), "{sign} of {text:?} in {shown}");
        }
        for put in ["<!---->", "<z->"] {
            let more = shown.matches(put).count() > text.matches(put).count();
            assert!(!more, "{text:?} gives {shown}");
        }
        assert!(text.contains('\\') || !shown.contains(r"\\"), "{text:?} gives {shown}");
    }
}

#[test]
fn no_word_gets_lost() {
    // `W` stands for a word that has to be shown.
    let parts = [
        "W ",
        "W",
        "*W* ",
        "**W**",
        "~~W ~W~~ ",
        "`W`",
        "W! ",
        "[W](https://x.test/a) ",
        "![W](https://x.test/a)",
        "https://x.test/a ",
        "[a][ ]",
        "<b>W</b>",
        "<foo>",
        "<br>",
        "<p>W</p>",
        "<summary>W</summary>",
        "<img src=\"https://x.test/i\" alt=\"W <b> W\">",
        "[https://x.test/W_W_>W] ",
        "<b>www.x.test/*W*/W",
        "a <!-- b ---> W",
        "\n   <!-- a -->\n   W",
        "<img alt='W <i>W</i> <p>W' src='https://x.test/i'> ",
        "<Trans text=\"W <b>W</b>\"/>",
        "<Foo title=\"W<br>W\">W</Foo> ",
        "<option label=\"<p>W\">",
        "<a title=\"<div>\">W",
        "<b title=\"> W\">",
        "\n",
        "\n\n",
        "\n- ",
        "\n1. ",
        "\n> ",
        "\n  - ",
        "\n# ",
        "\n- [ ] ",
        "\n---\n",
        "\n<br>\n",
        "\n<foo>\n",
        "\n- <br>\n",
        "\n<img src=\"https://x.test/i\" alt=\"W\">\n",
        "\n<div>\n",
        "\n\n[W]: x y\n",
        "\n\n| W | W |\n|---|---|\n| W | W |\n",
        "\n\n[a]: https://x.test/a\n| W |\n|---|\n",
        "\n```\nW\n```\n",
        "\n    W\n",
    ];
    let mut next = numbers();
    for _ in 0..8000 {
        let mut words = 0;
        let mut text = String::new();
        for _ in 0..next(16) {
            for (index, piece) in parts[next(parts.len())].split('W').enumerate() {
                if index > 0 {
                    text.push_str(&format!("w{words}x"));
                    words += 1;
                }
                text.push_str(piece);
            }
        }
        let document = parse(&text, Breaks::Kept);
        assert!(!document.shortened, "{text:?}");
        let shown = format!("{:?}", document.blocks);
        for word in 0..words {
            assert!(shown.contains(&format!("w{word}x")), "w{word}x of {text:?} is not in {shown}");
        }
    }
}

/// Random numbers below a limit, the same ones each time.
fn numbers() -> impl FnMut(usize) -> usize {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    }
}

/// The promises made at [`Inline`] and [`Block`].
fn check(blocks: &[Block], text: &str) {
    fn flat(inlines: &[Inline], in_link: bool, out: &mut String, text: &str) {
        assert!(!inlines.is_empty(), "nothing to show in {text:?}");
        for inline in inlines {
            match inline {
                Inline::Text(part) | Inline::Code(part) => {
                    assert!(!part.is_empty() && !part.contains(['\n', '\r', '\t']), "{part:?} in {text:?}");
                    out.push_str(part);
                }
                Inline::Break => out.push('\n'),
                Inline::Strong(inner) | Inline::Emphasis(inner) | Inline::Strike(inner) => {
                    flat(inner, in_link, out, text)
                }
                Inline::Link { label, .. } => {
                    assert!(!in_link, "a link in a link in {text:?}");
                    flat(label, true, out, text);
                }
            }
        }
    }
    let line = |inlines: &[Inline]| {
        let mut shown = String::new();
        flat(inlines, false, &mut shown, text);
        assert!(!shown.contains("  "), "{shown:?} in {text:?}");
        assert!(
            shown.split('\n').all(|line| !line.starts_with(' ') && !line.ends_with(' ')),
            "{shown:?} in {text:?}"
        );
    };
    for block in blocks {
        match block {
            Block::Heading(inner) | Block::Paragraph(inner) => line(inner),
            Block::Quote(inner) => check(inner, text),
            Block::List { items, .. } => items.iter().for_each(|item| check(item, text)),
            Block::Table { header, rows } => {
                assert!(rows.iter().all(|row| row.len() == header.len()), "{text:?}");
                header
                    .iter()
                    .chain(rows.iter().flatten())
                    .filter(|cell| !cell.is_empty())
                    .for_each(|cell| line(cell));
            }
            Block::Code(_) | Block::Rule => {}
        }
    }
}
