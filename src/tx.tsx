import { Fragment, type ReactNode } from 'react';
import { counted, num, t } from './words';

type Places = Record<string, ReactNode>;

function put(text: string, places: Places): ReactNode {
  return text.split(/(\{\w+\})/).map((part, i) => {
    const name = part.startsWith('{') ? part.slice(1, -1) : '';
    return <Fragment key={i}>{name in places ? places[name] : part}</Fragment>;
  });
}
/** A text with elements in it: a bold name, a link, a button. */
export const tx = (key: string, places: Places): ReactNode => put(t(key), places);
/** The same for a number of things. */
export const txn = (key: string, n: number, places: Places = {}): ReactNode => put(counted(key, n), { n: num(n), ...places });
