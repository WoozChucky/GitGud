// Searches that gud-diff is compared with Monaco on.
const code = [
  'import { Foo, foo } from "./foo.ts";', '', 'export function fooBar(a: number, b = 10): string {', '\tconst foo_bar = a * 2 + b; // foo-bar, FOO', '  if (a > 100 && b < 0x1F) {', '    return `${foo_bar}`;', '  }', "  return 'a.b.c' + [1, 22, 333].join('');", '}', '   ', 'foo foo foofoo Foo_foo foo', '(a)(b)[c]{d}^$|?*+.\\',
].join('\n');
const scripts = [
  'Straße STRASSE straẞe ſ s K k K Å å Å', 'Größe größe GRÖSSE', 'İstanbul istanbul ISTANBUL ıstanbul', 'ΣΊΣΥΦΟΣ σίσυφος Σίσυφος', 'こんにちは、世界。世界', 'Привет привет ПРИВЕТ', '😀 a😀b 😀😀 👨‍👩‍👧',
  'x\u2028y\u2029z', 'no\u00a0break\u3000wide\ufeffmark\u0085next', 'cafe\u0301 café', '١٢٣ 123 ½', 'a\0b\x1b[0m',
].join('\n');
const long = `${'ab '.repeat(12_000)}\n${'x'.repeat(50)}`;
// Lines on which one match takes hundreds of steps.
const words = [
  'a'.repeat(300), `${'x'.repeat(150)} = ${'y'.repeat(150)};`, '    let value = compute(first, second, third) + other_function_with_a_long_name(argument_number_one, argument_number_two);'.repeat(3),
].join('\n');
export const texts = { code, words, 'code with CRLF': code.replaceAll('\n', '\r\n') + '\r\n', scripts, long, empty: '', 'blank lines': '\n\n\n', 'byte order mark': '\ufefffoo\nfoo' };

const plain = {
  code: ['foo', 'Foo', 'FOO', 'foo_bar', 'foo-bar', ' ', '  ', '\t', '.', '(a)', '\\', '$|?*+.', '[1, 22', 'nothing like it', '10', 'foofoo', 'o', '', '\n', '}\n   \nfoo', 'foo\n(a)', '\n\n', '"', "''"],
  'code with CRLF': ['foo', '\n', '}\n   \nfoo', '\r\n', '\n\n', '}\n'],
  scripts: ['straße', 'STRASSE', 's', 'k', 'å', 'größe', 'istanbul', 'İ', 'σ', 'ς', 'ΣΊΣΥΦΟΣ', '世界', 'привет', '😀', '\ud83d\ude00\ud83d\ude00', '👨', 'é', 'e\u0301', '\u00a0', '\u2028', '123', 'y'],
  long: ['a', 'b a', 'x', 'xx', ' '],
  empty: ['a', '\n'], 'blank lines': ['\n', ' '], 'byte order mark': ['foo', '\ufeff'],
};
const patterns = {
  code: [
    'fo+', '^foo', 'foo$', '^', '$', '^$', '^\\s*$', '', 'a*', 'x*', '(?:)', '.', '.*', '.+?', '\\d+', '\\D', '\\w+', '\\W+', '\\bfoo\\b', '\\Bfoo', 'foo\\B', '\\b', '\\B', '\\s+', '\\S+', '\\s*$',
    '[a-c]', '[^a-z\\s]', '[]', '[^]', '[^]+', '[[]', '[\\]]', '[a&&b]', '[a--b]', '[~~]', '[\\w.]+', '[\\d-]', '[\\-a]', '[+--]', '[\\b]', '[$^]', '[\\W]', '[^\\W]', '[&&]', '[^&&]', '[\\s\\S]',
    'foo|bar', '(foo|bar)+', '(?:foo){2}', 'o{2}', 'o{1,}', 'o{0}', 'o{1,2}?', '\\d{2,3}', '(o)\\1', '(?<x>o)\\k<x>', '(f)|(b)\\1', '\\1(o)', '(a)|\\1b', '(?=foo)', 'foo(?=bar)', 'foo(?!bar)', '(?<=foo)bar', '(?<!foo)foo', '(?<=^|\\s)\\w+', '(?<=(\\w)\\w)o',
    '\\.', '\\/', '\\(a\\)', '\\{', '\\}', '\\$', '\\^', '\\|', '\\\\', '\\x66oo', '\\u0066oo', '\\u{66}oo', '\\cI', '\\t', '\\0', '\\n', '}\\n', '\\n\\s*foo', '^\\s*foo.*\\n', '^$\\n', '\\}\\n', '[\\n]', '\\r', '\\r\\n', '(?:.|\\n)+?;', '\\n$', '\\W$', '^\\W',
    '\\p{Lu}', '\\P{L}+', '\\p{Script=Latin}+', '[\\p{Lu}\\d]', '\\p{ASCII_Hex_Digit}{2}', '(?i:FOO)', '(?i:F)oo', '(?-i:Foo)', '(?s:.)', '(?m:^)f',
    // Refused by JavaScript, some of them accepted by other engines.
    '(', ')', '[', ']', '{', '}', 'a{', 'a{1', 'a{2,1}', '*', '+a', 'a**', 'a++', 'a?+', '\\', '\\a', '\\A', '\\z', '\\Z', '\\G', '\\K', '\\h', '\\R', '\\X', '\\Q', '\\-', '\\_', '\\e', '\\"', '\\ ', '\\8', '\\2(a)', '\\00', '\\01', '\\k<x>', '\\k', '\\x6', '\\u006', '\\u{110000}', '\\u{}', '\\c1', '\\c', '\\p{Nope}', '\\p', '\\p{L', '\\pL',
    '(?', '(?<x', '(?<>a)', '(?<1>a)', '(?<x>a)(?<x>b)', '(?<x>a)|(?<x>b)', '(?<x>(?<x>a))', '(?:(?<x>a)|(?<x>b))\\k<x>', '(?P<x>a)', '(?#a)', '(?>a)', '(?x:a b)', '(?i)foo', '(?u:a)', '(?ii:a)', '(?-:a)', '(?i-i:a)', '(?=a)*', '(?<=a)*', '(?=a)+', '\\b+', '^*', '$+', '[b-a]', '[\\w-z]', '[a-\\d]', '[[:alpha:]]', '[\\B]', '[\\c]', '[a', 'a|*', '(*)', '(?:', 'a{99999999999}',
  ],
  'code with CRLF': ['foo$', '\\n', '\\r', '\\r\\n', '^\\s*$', ';\\n', ';$', '\\}\\n', '\\n\\n', '^.*\\n', '$', '^', '\\s+\\n', '\\W'],
  scripts: [
    '.', '\\w+', '\\W', '\\b\\w', '\\s', '\\S+', '[^\\s]+', 'stra(ß|ss)e', '[å]', '[K]', '[ſ]', '[^k]', '\\u212a', '\\ud83d\\ude00', '\\u{1f600}', '\\ud83d', '\\ude00', '[\\ud83d\\ude00]', '[😀-😂]', '[^😀]', '😀{2}', '\\p{L}+', '\\p{Lu}', '\\p{Script=Cyrillic}+', '\\p{sc=Greek}', '\\p{scx=Han}+', '\\p{Emoji_Presentation}', '\\p{Extended_Pictographic}', '\\p{General_Category=Decimal_Number}+', '\\p{gc=Nd}', '\\p{Nd}', '\\P{ASCII}+', '\\p{Any}', '\\p{White_Space}', '\\p{Letter}', '\\p{Hiragana}',
    'x.y', 'x[^]y', 'y$', '^y', 'x$\\n?', '^y|\\n', 'z$|\\n', '\\d+', 'é', 'e.', 'σ', '(σ)\\1', '(?<=😀)b', '\\B', '\\p{sc=Unknown}', '(?<=a.)b', 'İ', 'ı', 'i', '\\0', '\\x1b\\[', '\\u0085', '$', '^', 'x*',
  ],
  // Repeats of what can be empty, for which it matters whether a round has found something yet.
  // Only those that Monaco finishes: when nothing matches at the end, many of them take it forever.
  words: ['(?:\\w*?)+', '(?:\\s|\\w*?)+', '(?:a*?)+$', '(?:a*?)*', '^(?:(?:a?)*?)*$', '(?:\\w??\\W??)*;$', '(?:\\w??){2,}', '(?:(?:\\w??)*?\\s??)*', '(?<=^(?:\\w*?\\s*?)+)=', '(?:|\\w)+', '(\\w*?)+(?:A?.)', '(?:bb|\\w*?)*'],
  long: ['ab', 'a|b', '\\w+', '\\s', 'x{10}', '(ab )+', '$', ' $'],
  empty: ['a*', '^', '$', '^$', '.', '\\n'], 'blank lines': ['^', '$', '^$', '\\n', '\\n+', '^\\n', '\\s'], 'byte order mark': ['^foo', '\\ufeff'],
};
// First and last line and column of a selection, counted from 1.
const within = [[1, 10, 1, 25], [11, 5, 11, 15], [11, 1, 11, 1], [3, 20, 5, 1], [3, 20, 5, 4], [9, 2, 12, 5], [12, 21, 13, 1]].flatMap(within =>
  [['foo', false], ['^\\w+', true], ['$', true], ['(?<=foo)o*', true], ['\\n', true], ['foo$', true]]
    .flatMap(([query, regex]) => ['code', 'code with CRLF'].map(text => ({ text, query, regex, within }))));
const inEmoji = [[7, 1, 7, 5], [7, 4, 7, 7], [7, 5, 7, 6], [7, 6, 7, 20]].flatMap(within => ['.', '😀', '\\w', ''].map(query => ({ text: 'scripts', query, regex: true, within })));
const all = (queries, regex) => Object.entries(queries).flatMap(([text, queries]) => queries.map(query => ({ text, query, regex })));

export const searches = [...all(plain, false), ...all(patterns, true), ...within, ...inEmoji];
