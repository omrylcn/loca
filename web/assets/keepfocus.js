"use strict";
// Keeping the focus on its control when a list that follows the Building is drawn again while someone is on it with the keyboard.

/// What names a control across a redraw: its id, or its data attributes.
function focusKey(el) {
  if (el.id) return `#${el.id}`;
  return [...el.attributes].filter(a => a.name.startsWith("data-")).map(a => `${a.name}=${a.value}`).join("&");
}

function withFocusKey(box, key) {
  return key ? [...box.querySelectorAll("*")].filter(el => focusKey(el) === key) : [];
}

/// The control inside `box` that has the focus, taken before the redraw;
/// null when the focus is elsewhere.
function heldFocus(box) {
  const el = document.activeElement;
  if (!el || el === box || !box.contains(el)) return null;
  const key = focusKey(el);
  return { key, nth: withFocusKey(box, key).indexOf(el), from: el.selectionStart ?? null, to: el.selectionEnd ?? null };
}

/// Focus the same control in `box` as it is drawn now, with its caret. False
/// when it is gone or cannot take the focus, or nothing in `box` had it.
function giveFocusBack(box, held) {
  const same = held ? withFocusKey(box, held.key) : [];
  const again = same[held?.nth] || same[0];
  if (!again) return false;
  again.focus({ preventScroll: true });
  if (held.from !== null && again.setSelectionRange) again.setSelectionRange(held.from, held.to);
  return document.activeElement === again;
}
