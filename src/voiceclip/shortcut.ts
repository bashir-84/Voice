import type { KeyboardEvent } from 'react';

const supported = /^(Space|Enter|Escape|Tab|Backspace|Delete|Insert|Home|End|PageUp|PageDown|Arrow(Right|Left|Up|Down)|PrintScreen|Pause|Minus|Equal|Bracket(Left|Right)|Backslash|Semicolon|Quote|Backquote|Comma|Period|Slash|F([1-9]|1[0-9]|2[0-4])|Numpad[0-9])$/;

export function captureShortcut(event: KeyboardEvent<HTMLInputElement>) {
  const modifiers = [
    event.ctrlKey && 'Ctrl', event.altKey && 'Alt',
    event.shiftKey && 'Shift', event.metaKey && 'Super',
  ].filter(Boolean);
  const modifierOnly = /^(Control|Alt|Shift|Meta)(Left|Right)$/.test(event.code);
  const key = /^(Key[A-Z]|Digit[0-9])$/.test(event.code) ? event.code.slice(-1)
    : supported.test(event.code) ? event.code : '';
  return {
    value: [...modifiers, key || (!modifierOnly ? event.key : '')].filter(Boolean).join('+'),
    complete: modifiers.length > 0 && !!key,
  };
}
