---
name: responsive-breakpoint-check
description: Verify a layout holds at the widths it claims to support.
---

# responsive-breakpoint-check

Use when a page gets a new layout, or a breakpoint value changes.

## Matrix

Pick widths from the support statement, not from device names: the narrowest
supported width, the width where the layout switches, one width just below and
one just above each switch, and the widest supported width. Test the switch
boundaries; that is where layouts break.

## Check per width

1. No horizontal scrolling of the page body. Deliberately scrollable regions are
   fine and must be marked.
2. Text does not overflow its container, and no word is truncated without an
   accessible full value.
3. Tap targets are at least 44 by 44 CSS pixels where touch is supported.
4. Content order matches the DOM order; a visual reorder without a DOM reorder
   breaks keyboard users.
5. Fixed or sticky elements do not cover content or the focused element.
6. Tables either fit, scroll inside their own container, or switch to a stacked
   layout. Never let a table widen the page.
7. Images and media respect the container width and keep aspect ratio.
8. The layout survives a virtual keyboard opening on the narrowest width.

## Between sizes

Resize continuously from the narrowest to the widest and watch for a range where
the layout is wrong even though both endpoints are fine. Overlapping media queries
usually produce exactly this.

## Verify

- Screenshots at each width, stored with the viewport in the name.
- No element wider than the viewport in the narrowest case.
- Orientation change on a phone does not lose scroll position or state.

## Output

Report widths tested, failures with the element and width, and the breakpoints
that need adjusting.
