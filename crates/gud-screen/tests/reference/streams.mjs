// Output put together by hand, for what the recorded programs do not use.
// Windows' console passes on what programs print only after it has drawn it
// itself, so that most of this never comes from there.

const lines = (from, to) => Array.from({ length: to - from + 1 }, (_, at) => `line ${from + at}`).join('\r\n');
const screen = lines(1, 10);

/** Name, columns, rows, output. */
export const streams = [
  ['scrolling', 20, 5, lines(1, 30)],
  ['wrapping', 10, 5, '0123456789abc\r\n0123456789\r\nx\r\n01234567890123456789x'],
  ['wrapping, then back', 10, 5, '0123456789\rA\n\r0123456789\bB\x1b[1;10Hxy'],
  ['wrapping off', 10, 3, '\x1b[?7l0123456789abc\x1b[?7h\r\n0123456789abc'],
  ['wide at the edge', 5, 4, 'abcd日本\r\nab日本日'],
  ['wide, written over', 10, 4, '日本日本\x1b[1;2Hx\x1b[1;5Hy\r\n日本日本\x1b[2;4H\x1b[K\r\n日本日本\x1b[3;2H\x1b[1K'],
  ['wide, written over where the line is wrapped', 8, 4, 'ｆｕｌｌe\x1b[1;7H-\x1b[4;1Hx'],
  ['wide, written over by another where the line is wrapped', 8, 4, 'ｆｕｌｌe\x1b[1;6H漢\x1b[4;1Hx'],
  ['wide, erased in part', 10, 4, '日本日本\x1b[1;2H\x1b[X\r\n日本日本\x1b[2;2H\x1b[P\r\n日本日本\x1b[3;2H\x1b[@'],
  ['combining', 10, 3, 'e\u0301a\u0308\u0323o日\u0301x\r\n012345678e\u0301\u0302z'],
  ['tabs', 40, 6, 'a\tb\tc\r\n1234567\tx\r\n12345678\ty\r\n\t\t\t\t\t\tend\r\n\x1b[3g\x1b[5G\x1bH\r\tz\x1b[2Iq\x1b[Zr'],
  ['moving', 20, 8, `${screen}\x1b[3;5HA\x1b[2AB\x1b[3BC\x1b[4DD\x1b[2CE\x1b[2EF\x1b[1FG\x1b[7GH\x1b[4dI\x1b[2;2fJ\x1b[99;99HK\x1b[99A\x1b[99DL`],
  ['saving the cursor', 20, 6, '\x1b[31mred\x1b7\x1b[0m\r\n\r\nplain\x1b8more\x1b[s\x1b[5;5H\x1b[ulast'],
  ['erasing', 12, 8, `${screen}\x1b[2;4H\x1b[K\x1b[3;4H\x1b[1K\x1b[4;4H\x1b[2K\x1b[5;3H\x1b[3X\x1b[7;3H\x1b[J`],
  ['erasing upwards', 12, 6, `${screen}\x1b[4;4H\x1b[1J`],
  ['erasing upwards from the second row', 12, 6, `${screen}\x1b[2;4H\x1b[1J`],
  ['erasing at the edge', 10, 4, '0123456789\x1b[K\r\n0123456789\x1b[J\r\n0123456789\x1b[1K'],
  ['erasing with a colour', 12, 6, `${screen}\x1b[44m\x1b[2;4H\x1b[K\x1b[4;1H\x1b[2K\x1b[5;4H\x1b[J\x1b[0m`],
  ['erasing everything', 12, 5, `${screen}\x1b[2J!\x1b[3Jnow\x1b[H\x1b[2Jagain`],
  ['inserting and deleting characters', 20, 5, 'abcdef\x1b[1;3H\x1b[2@XY\r\nabcdef\x1b[2;3H\x1b[2P\r\nabcdef\x1b[3;3H\x1b[4h123\x1b[4l456'],
  ['inserting and deleting lines', 20, 8, `${screen}\x1b[3;4H\x1b[2LX\x1b[6;4H\x1b[1MY`],
  ['lines that scroll', 20, 8, `${screen}\x1b[3;6r\x1b[6;1H\r\nnew\r\nnewer\x1b[3;1H\x1bMup\x1b[2Sx\x1b[1Ty\x1b[r\x1b[8;1Hend\r\nafter`],
  ['lines that scroll, inserting', 20, 8, `${screen}\x1b[3;6r\x1b[4;4H\x1b[LA\x1b[5;3H\x1b[MB\x1b[8;2H\x1b[LC\x1b[1;2H\x1b[MD`],
  ['inserting and deleting lines behind the last column, where none scroll', 12, 8, `\x1b[5;7r\x1b[2;1H0123456789ab\x1b[2LX\x1b[3;1H0123456789ab\x1b[9MY\x1b[8;1H0123456789ab\x1b[LZ`],
  ['lines that scroll, wrongly', 20, 5, `${screen}\x1b[4;2r\x1b[HA\x1b[3;3r\x1b[5;5HB\x1b[0;99r\x1b[2;2HC\x1b[9;12r\x1b[3;3HD`],
  ['origin', 20, 8, `${screen}\x1b[3;6r\x1b[?6h\x1b[1;1HA\x1b[99;1HB\x1b[2;2H\x1b[?6lC\x1b[1;5HD`],
  ['scrolling into the history', 20, 5, `${lines(1, 8)}\x1b[1;3r\x1b[3;1H\r\na\r\nb\x1b[r`],
  ['other screen', 20, 5, `${lines(1, 8)}\x1b[?1049h\x1b[H\x1b[31mother\x1b[0m\r\n${lines(1, 7)}\x1b[?1049lback`],
  ['other screen, older', 20, 5, `${lines(1, 8)}\x1b[?47h\x1b[Hother\x1b[?47lback\x1b[?1047hagain\x1b[?1047lend`],
  ['other screen, still on', 20, 5, `${lines(1, 8)}\x1b[?1049h\x1b[2;3Hhere`],
  ['other screen and scrolling lines', 20, 6, `${screen}\x1b[2;4r\x1b[?1049h\x1b[6;1Ha\r\nb\r\nc\x1b[?1049l\x1b[4;1H\r\nx`],
  ['colours', 30, 5, '\x1b[31ma\x1b[1mb\x1b[91mc\x1b[7md\x1b[27me\x1b[22;38;5;1mf\x1b[1mg\x1b[38;5;200mh\x1b[48;5;17mi\x1b[38;2;1;2;3mj\x1b[48;2;200;100;50mk\x1b[7ml\x1b[39;49mm\x1b[0mn'],
  ['colours with colons', 30, 3, '\x1b[38:5:9ma\x1b[38:2::10:20:30mb\x1b[48:2::1:2:3mc\x1b[0;4:3md\x1b[4:0me\x1b[58:5:1;4mf\x1b[59mg'],
  ['inverse', 30, 3, '\x1b[7ma\x1b[1mb\x1b[2mc\x1b[41md\x1b[32me\x1b[22mf\x1b[27mg'],
  ['attributes', 40, 3, '\x1b[1mb\x1b[2md\x1b[3mi\x1b[4mu\x1b[5mblink\x1b[8mh\x1b[9ms\x1b[21mU\x1b[22mn\x1b[23mn\x1b[24mn\x1b[25mn\x1b[28mn\x1b[29mn\x1b[;mx\x1b[1;;4my'],
  ['underlines', 40, 3, '\x1b[4ma\x1b[21mb\x1b[4:3mc\x1b[4:4md\x1b[4:5me\x1b[4:1mf\x1b[4:0mg\x1b[4:2mh\x1b[24mi'],
  ['links', 40, 4, '\x1b]8;;http://a.b/c\x07link\x1b]8;;\x07 text \x1b]8;id=1;https://a.b/\x1b\\one\x1b]8;id=1;https://a.b/\x1b\\two\x1b]8;;\x1b\\.'],
  ['links with a style', 40, 4, '\x1b]8;;http://a.b/c\x07a\x1b[4mb\x1b[4:3mc\x1b[24md\x1b[1;31me\x1b[0mf\x1b]8;;\x07g\x1b[4mh\x1b]8;;http://a.b/c\x07i\x1b]8;;\x07j\x1b[0mk'],
  ['links, wrapped and wide', 10, 6, '12\x1b]8;;http://a.b/c\x0734567 89日日日\ta\r\nb\x1b]8;;\x07\r\nc'],
  ['links, changed', 20, 6, `\x1b]8;;http://a.b/c\x07${lines(1, 5)}\x1b[2;3H\x1b[K\x1b[3;2H\x1b[2X\x1b[4;2H\x1b[2P\x1b[5;2H\x1b[2@\x1b[1;3Hx\x1b]8;;\x07y\x1b[1;7H\x1b[J`],
  ['line drawing', 20, 4, '\x1b(0lqqk\r\nx  x\r\nmqqj\x1b(Bq\x1b)0\x0eq\x0fq'],
  ['repeating', 20, 4, 'ab\x1b[5b\r\n日\x1b[3b\r\n-\x1b[30b'],
  ['reset', 20, 4, `${lines(1, 8)}\x1b[31m\x1b[2;3r\x1b[?6h\x1bcnew`],
  ['the letter E', 10, 4, 'text\x1b[2;2H\x1b#8x'],
  ['next line', 20, 4, 'one\x1bEtwo\x1bDthree\x1bMfour\x0bfive\x0csix'],
  ['new line mode', 20, 5, '\x1b[20hone\ntwo\x1b[20l\nthree'],
  ['strings', 30, 4, 'a\x1b]0;title\x07b\x1bPq#0;1\x1b\\c\x1b_app\x1b\\d\x1b^pm\x1b\\e\x1b]unknown\x1b\\f\x1b[?9001hg\x1b[>4;2mh\x1b[=1ui'],
  ['cut short', 30, 3, 'a\x1b[3\x18b\x1b[3\x1b[31mc\x1b]0;x\x1b[32md\x1b[1\r2me'],
  ['zero width and control characters', 30, 3, 'a\u200bb\u0001c\u0005d\u200ee\ufefff'],
  ['wrapped, then changed', 10, 6, '0123456789abc\x1b[1;5H\x1b[K\x1b[1;8Hxyz\r\n\x1b[4;1H0123456789abc\x1b[5;1H\x1b[K\x1b[4;9H\x1b[P\x1b[4;1H\x1b[X'],
  ['wrapped, then cleared', 10, 6, '0123456789abc\x1b[2;2H\x1b[J\x1b[4;1H0123456789abc\x1b[5;1H\x1b[2K\r\nx'],
];

/**
 * Streams put together at random, always the same ones. Left out is what is
 * known to differ, see README.md: insert mode, saving the cursor, ESC D and
 * ESC E, and wrapping turned off with wide characters.
 */
export const random = count => made('random', count, 20260101, 3, 25, [], /$^/g);

/**
 * The same, but longer than the 512 bytes that are parsed at once, and with
 * characters of two and three bytes, so that many of them are cut in two.
 * More that is known to differ is taken out, because here it adds up:
 * ESC[?6h, ESC[e and ESC[1J.
 */
export const long = count => made('long', count, 20261224, 150, 100, [
  'Correção à é não ', 'данных и файлов ', 'ß-é─', 'ő', 'α β ', '│ ├─ ', '한 ｆ', ' a',
], /\x1b\[(\?6h|\d*e|1J)/g);

function* made(name, count, seed, least, more, words, without) {
  const below = limit => {
    seed ^= seed << 13;
    seed ^= seed >>> 17;
    seed ^= seed << 5;
    seed >>>= 0;
    return seed % limit;
  };
  const pick = list => list[below(list.length)];
  const number = () => pick(['', '0', '1', '2', '3', '7', '99']);
  const texts = ['text ', 'x', ' ', 'abcdefg', '0123456789', '日本', 'e\u0301', '\r\n', '\r\n', '\n', '\r', '\t', '\b', ...words];
  const styles = ['0', '1', '2', '3', '4', '7', '9', '22', '24', '27', '31', '42', '91', '39', '49', '38;5;200', '48;2;1;2;3'];
  const others = [
    '\x1bM', '\x1b[?6h', '\x1b[?6l', '\x1b[?1049h', '\x1b[?1049l', '\x1b[?47h', '\x1b[?47l',
    '\x1bH', '\x1b[g', '\x1b[3J', '\x1b(0', '\x1b(B', '\x1bc',
  ];
  const sequence = () => pick([
    () => `\x1b[${number()}${pick([...'ABCDEFGHJKLMPSTX@`adeIZ'])}`,
    () => `\x1b[${number()}${pick([...'ABCDEFGHJKLMPSTX@`adeIZ'])}`,
    () => `\x1b[${number()};${number()}${pick(['H', 'r'])}`,
    () => `\x1b[${pick(styles)}m`,
    () => `x\x1b[${number()}b`,
    () => pick(others),
  ])();
  for (let at = 1; at <= count; at++) {
    const [columns, rows] = [6 + below(14), 3 + below(6)];
    let output = '';
    for (let parts = least + below(more); parts > 0; parts--) output += below(3) ? pick(texts) : sequence();
    yield [`${name} ${at}`, columns, rows, output.replace(without, '')];
  }
}
