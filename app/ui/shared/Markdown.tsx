import { Fragment, useMemo, type ReactNode } from 'react';
import { Lexer, lexer, type Token, type Tokens } from 'marked';
import './markdown.css';

type Props = {
  text: string;
  onLink: (url: string) => void;
  /** Single line breaks count, as in comments on GitHub. */
  breaks?: boolean;
};
/** `onLink` is null inside a link, where nothing else can be clicked. */
type Context = { onLink: Props['onLink'] | null; breaks: boolean };

/** Shows Markdown from outside the app. It is built from parsed tokens, never
 * from HTML: nothing in the text can run or load anything. Pictures become
 * links, and links open only when clicked. */
export function Markdown({ text, onLink, breaks = false }: Props) {
  const tokens = useMemo(() => lexer(unwrap(text), { gfm: true, breaks }), [text, breaks]);
  return <div className="md">{render(tokens, { onLink, breaks })}</div>;
}

/** Tags people use for layout in issues; their text matters, they do not. */
const LAYOUT = /<\/?(?:a|b|blockquote|center|code|details|div|em|font|h[1-6]|i|kbd|li|ol|p|picture|small|source|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)(?:\s[^<>]*)?\/?>/gi;

/** HTML as Markdown: comments and layout go, web pictures and links stay as
 * links. Any other tag is left alone and shown as text. */
function plain(html: string): string {
  const attribute = (tag: string, name: string) => new RegExp(`\\s${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s"'>]+))`, 'i').exec(tag)?.slice(1).find(Boolean) ?? '';
  const link = (tag: string, text: string, url: string) =>
    /^https?:\/\/[^\s()<>]+$/i.test(url) ? `[${text.replace(/[[\]<>\\]/g, '').trim() || 'image'}](${url})` : tag;
  return html
    .replace(/<!--[\s\S]*?(?:-->|$)/g, '')
    .replace(/<img\s[^<>]*>/gi, tag => link(tag, attribute(tag, 'alt'), attribute(tag, 'src')))
    .replace(/<a\s[^<>]*>([^<>[\]]*)<\/a>/gi, (tag, text) => link(tag, text, attribute(tag, 'href')))
    .replace(/<summary>([^<>]*)<\/summary>/gi, '\n\n**$1**\n\n')
    .replace(/<(?:br|hr)\s*\/?>/gi, '  \n')
    .replace(LAYOUT, '');
}

/** Models sometimes wrap the whole answer in a code fence. */
function unwrap(text: string): string {
  const fenced = /^\s*```(?:markdown|md)[ \t]*\n([\s\S]*?)\n```\s*$/i.exec(text);
  return fenced ? fenced[1] : text;
}

/** The characters that `&amp;`, `&#39;` and the like stand for: marked leaves
 * them to its HTML writer. The browser knows the names. It is given one at a
 * time, in a field that holds nothing but text, so no element can come of it. */
function decode(text: string): string {
  return text.replace(/&(?:#(\d{1,7})|#x([\da-f]{1,6})|[a-z][a-z\d]*);/gi, (entity, decimal, hex) => {
    if (decimal || hex) {
      const code = decimal ? parseInt(decimal, 10) : parseInt(hex, 16);
      return code === 0 || code > 0x10ffff || code >= 0xd800 && code <= 0xdfff ? '\ufffd' : String.fromCodePoint(code);
    }
    const field = document.createElement('textarea');
    field.innerHTML = entity;
    // The browser also reads the start of a name, as in "&notit;", but keeps its ";".
    return field.value.endsWith(';') && entity !== '&semi;' ? entity : field.value;
  });
}

/** A paragraph that is one bold phrase is meant as a heading. */
const isHeading = ({ tokens }: Tokens.Paragraph) => tokens.length === 1 && tokens[0].type === 'strong'
  || tokens.length === 2 && tokens[0].type === 'strong' && tokens[1].raw.trim() === ':';

function render(tokens: Token[] | undefined, context: Context): ReactNode {
  return tokens?.map((token, index) => <Fragment key={index}>{node(token as Tokens.Generic, context)}</Fragment>);
}

function link(url: string, label: ReactNode, { onLink }: Context): ReactNode {
  return onLink && /^https?:\/\//i.test(url)
    ? <button type="button" className="md-link" title={url} onClick={() => onLink(url)}>{label}</button>
    : label;
}

function node(token: Tokens.Generic, context: Context): ReactNode {
  const inner = () => render(token.tokens, context);
  switch (token.type) {
    case 'space': case 'def': return null;
    case 'heading': return <h4>{inner()}</h4>;
    case 'paragraph': return isHeading(token as Tokens.Paragraph) ? <h4>{render((token.tokens![0] as Tokens.Strong).tokens, context)}</h4> : <p>{inner()}</p>;
    case 'strong': return <strong>{inner()}</strong>;
    case 'em': return <em>{inner()}</em>;
    case 'del': return <del>{inner()}</del>;
    case 'codespan': return <code>{token.text}</code>;
    case 'code': return <pre><code>{token.text}</code></pre>;
    case 'blockquote': return <blockquote>{inner()}</blockquote>;
    case 'br': return <br/>;
    case 'hr': return <hr/>;
    case 'checkbox': return token.checked ? '☑ ' : '☐ ';
    case 'image': return link(decode(token.href), decode(token.text || token.href), context);
    case 'link': return link(decode(token.href), render(token.tokens, { ...context, onLink: null }), context);
    case 'html': {
      const text = plain(token.raw);
      if (text === token.raw) return text;
      if (token.block) return render(lexer(text, { gfm: true, breaks: context.breaks }), context);
      return /^<br/i.test(token.raw) ? <br/> : render(Lexer.lexInline(text), context);
    }
    case 'list': {
      const items = (token as Tokens.List).items.map((item, index) => <li key={index}>{render(item.tokens, context)}</li>);
      return token.ordered ? <ol start={token.start || 1}>{items}</ol> : <ul>{items}</ul>;
    }
    case 'table': {
      const { header, rows } = token as Tokens.Table;
      return <div className="md-table"><table>
        <thead><tr>{header.map((cell, index) => <th key={index}>{render(cell.tokens, context)}</th>)}</tr></thead>
        <tbody>{rows.map((row, index) => <tr key={index}>{row.map((cell, column) => <td key={column}>{render(cell.tokens, context)}</td>)}</tr>)}</tbody>
      </table></div>;
    }
    // Text holds nested tokens inside list items; anything unknown stays readable.
    default: return token.tokens ? inner() : token.type === 'text' ? decode(token.text) : token.type === 'escape' ? token.text : token.raw;
  }
}
