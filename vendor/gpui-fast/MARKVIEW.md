# gpui-fast, patched for markview

A copy of [gpui-fast](https://github.com/longbridge/gpui-fast) 0.1.10 from
crates.io (Apache-2.0, see LICENSE), wired in through `[patch.crates-io]` in
the workspace Cargo.toml.

One change: tooltips hang from the element they describe. Upstream places a
tooltip at the pointer, so it lands somewhere different depending on where
the pointer entered the element. Here, a div's tooltip records the element's
bounds (`AnyTooltip::anchor`, set in `elements/div.rs`) and
`Window::prepaint_tooltip` centers the tooltip below that element, or above
it near the window's bottom edge. Tooltips with no anchor (text runs) keep
upstream's pointer placement. Search for `markview:` to find the edits.
