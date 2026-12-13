---
name: css-regression-review
description: Catch layout regressions from a style change before they reach users.
---

# css-regression-review

Use when a change touches shared styles, a design token, a grid or a global
selector.

## Scope

1. List every selector the change affects and find the components that use them.
   Shared class names are the usual blast radius.
2. Identify global selectors, resets and tokens. A token change is a whole-app
   change.
3. Note the states each affected component has: hover, focus, active, disabled,
   empty, loading, error, long text.

## Check

1. Compare screenshots before and after at the same viewport, same data and same
   font loading state. A font that loads late makes diffs useless.
2. Check the three widths that matter: narrow phone, tablet, wide desktop.
3. Check with the longest realistic text and with a missing image.
4. Check dark and light themes when both exist.
5. Check the change under increased text size and at 200 percent zoom.

## Common regressions

- A fixed height that clips wrapped text.
- `overflow: hidden` hiding a focus ring.
- A z-index that covers a dialog or a dropdown.
- Flex or grid min-width that forces horizontal scroll on a narrow viewport.
- Specificity added to win a fight, which breaks the next override.

## Verify

- Screenshot diff reviewed, not only generated.
- No horizontal scrollbar at the narrowest supported width.
- Focus rings visible on every interactive element.
- Cascade unchanged for components outside the scope.

## Output

Report affected components, viewports checked, diffs accepted with reason, and
any selector increase in specificity.
