import type { Piece } from './highlight';

/** One line of code, coloured if `pieces` are of this very line. */
export function Code({ text, pieces }: { text: string; pieces: Piece[] | undefined }) {
  if (!pieces || pieces.map(piece => piece.text).join('') !== text) return <>{text}</>;
  return <>{pieces.map((piece, index) => <span className={piece.className} key={index}>{piece.text}</span>)}</>;
}
