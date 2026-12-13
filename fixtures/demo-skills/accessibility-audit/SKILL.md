---
name: accessibility-audit
description: Audit a page for keyboard, screen reader and contrast failures.
---

# accessibility-audit

Use on a new page or after a layout change, before handing it to review.

## Keyboard

1. Tab through the page and list every stop in order. The order must match the
   reading order.
2. Every interactive element is reachable and shows a visible focus ring. Do not
   accept `outline: none` without a replacement style.
3. Dialogs trap focus, close on Escape, and return focus to the element that
   opened them.
4. No keyboard trap and no element reachable only by mouse.

## Structure

1. One first-level heading per page, with no skipped levels.
2. Landmarks present: main, navigation, header, footer. A screen reader user
   navigates by them.
3. Lists are lists, tables are tables with header cells, buttons are buttons and
   links navigate. A clickable div is a defect even when it works with a mouse.
4. Every image has an alt decision: meaningful description, or empty alt for
   decorative. Icon-only buttons have an accessible name.
5. Form fields have programmatic labels, and errors are announced, not only
   coloured red.

## Visual

1. Text contrast at least 4.5 to 1, large text 3 to 1. Check placeholder text and
   disabled states separately.
2. Information never travels by colour alone.
3. Layout survives 200 percent zoom without losing content or requiring
   horizontal scroll.
4. Motion respects the reduced-motion preference.

## Verify

Run an automated checker for the mechanical rules, then do the keyboard pass and
one screen reader pass by hand. Automated tools miss most of the first section.
Record what was checked manually.

## Output

Report failures grouped by section, each with the element, the rule, and the fix.
