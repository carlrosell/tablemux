//! A query plan drawn as a tree: one row per step, with rows, estimates and each step's
//! share of the time (or of the cost, without ANALYZE), the costly steps highlighted.

use crate::plan::{compact, ms, Node, Plan};
use crate::ui::theme::{self, Theme};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

const INDENT: f32 = 16.0;
const PAD: f32 = 12.0;

fn share_color(th: &Theme, share: f32) -> Hsla {
    if share >= 0.5 {
        th.error
    } else if share >= 0.2 {
        th.warning
    } else {
        th.accent
    }
}

/// Draws `plan` for query tab `id`.
pub fn render(plan: &Plan, id: u64, th: &Theme, window: &Window) -> AnyElement {
    // the panel is about the window's width less the side panels; columns on the left go
    // first when it's narrow
    let w = f32::from(window.viewport_size().width) - 600.0;
    let show_bar = w >= 360.0;
    let time_w = if show_bar { 174.0 } else { 122.0 };
    let rows_w = if w >= 440.0 { 84.0 } else { 0.0 };
    let est_w = if plan.analyzed && w >= 640.0 { 84.0 } else { 0.0 };

    let head_label = |text: &str, width: f32| div().w(px(width)).flex_none().flex().justify_end().child(text.to_uppercase());
    let header = h_flex()
        .h(px(26.0))
        .w_full()
        .flex_none()
        .px(px(PAD))
        .border_b_1()
        .border_color(th.grid_line_soft)
        .text_size(px(10.0))
        .text_color(th.faint)
        .child(div().flex_1().min_w_0().child(if plan.analyzed { "STEP" } else { "STEP  ·  ESTIMATED, NOT RUN" }))
        .when(est_w > 0.0, |d| d.child(head_label("Estimate", est_w)))
        .when(rows_w > 0.0, |d| d.child(head_label(if plan.analyzed { "Rows" } else { "Est. rows" }, rows_w)))
        .child(head_label(if plan.analyzed { "Self time" } else { "Self cost" }, time_w));

    let max_share = plan.nodes.iter().map(|n| plan.share(n)).fold(0.0_f32, f32::max);
    let shared = Rc::new(plan.clone());
    let mut list = v_flex().w_full();
    for (i, n) in plan.nodes.iter().enumerate() {
        let share = plan.share(n);
        let h = if n.detail.is_empty() { 28.0 } else { 44.0 };
        let slowest = share > 0.0 && share == max_share && plan.nodes.len() > 1 && share >= 0.2;
        let faded = n.never_executed;
        let text_c = if faded { th.faint } else { th.text };
        let line1 = 14.0;
        let guide = th.grid_line;

        let mut row = div()
            .id(("plan-node", i))
            .relative()
            .w_full()
            .h(px(h))
            .flex_none()
            .border_b_1()
            .border_color(th.grid_line_soft)
            .hover(|s| s.bg(th.hover));
        if slowest {
            let c = share_color(th, share);
            row = row.bg(c.opacity(if th.dark { 0.1 } else { 0.08 })).child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(c));
        }
        // tree guides
        for (lvl, more) in n.guides.iter().enumerate() {
            let gx = PAD + lvl as f32 * INDENT + 5.0;
            if lvl + 1 < n.depth {
                if *more {
                    row = row.child(div().absolute().left(px(gx)).top_0().bottom_0().w(px(1.0)).bg(guide));
                }
            } else {
                row = row
                    .child(div().absolute().left(px(gx)).top_0().when(*more, |d| d.bottom_0()).when(!*more, |d| d.h(px(line1))).w(px(1.0)).bg(guide))
                    .child(div().absolute().left(px(gx)).top(px(line1)).w(px(INDENT - 8.0)).h(px(1.0)).bg(guide));
            }
        }
        let cx0 = PAD + n.depth as f32 * INDENT;
        if n.has_children {
            row = row.child(div().absolute().left(px(cx0 + 5.0)).top(px(line1 + 8.0)).bottom_0().w(px(1.0)).bg(guide));
        }

        // name, target and warning chips, then the numbers on the right
        let mut left = h_flex().flex_1().min_w_0().gap(px(6.0)).overflow_hidden().whitespace_nowrap().child(
            div().flex_none().text_size(px(12.5)).text_color(text_c).child(n.title.clone()),
        );
        if !n.target.is_empty() {
            left = left.child(div().min_w(px(30.0)).flex_shrink_1().overflow_hidden().text_ellipsis().text_size(px(12.0)).text_color(th.muted).child(n.target.clone()));
        }
        for (label, _) in &n.warnings {
            left = left.child(
                div().flex_none().h(px(18.0)).px(px(5.0)).rounded(px(5.0)).bg(th.warning.opacity(0.13)).text_color(th.warning).text_size(px(10.5)).flex().items_center().child(label.clone()),
            );
        }
        let num = |text: String, width: f32, c: Hsla| div().w(px(width)).flex_none().flex().justify_end().text_color(c).child(text);
        let mut right = h_flex().flex_none().font_family(theme::mono_font()).text_size(px(11.0));
        if est_w > 0.0 {
            let off = n.warnings.iter().any(|(l, _)| l.starts_with("Estimate"));
            let v = if faded { String::new() } else { compact((n.est_rows * n.loops.unwrap_or(1.0).max(1.0)).round()) };
            right = right.child(num(v, est_w, if off { th.warning } else { th.muted }));
        }
        if rows_w > 0.0 {
            right = right.child(if plan.analyzed {
                if faded {
                    num("never run".into(), rows_w, th.faint)
                } else {
                    num(compact(n.rows.unwrap_or(0.0)), rows_w, text_c)
                }
            } else {
                num(compact(n.est_rows), rows_w, text_c)
            });
        }
        let own = if plan.analyzed { ms(n.self_ms.unwrap_or(0.0)) } else { compact(n.self_cost.round()) };
        let bar_c = share_color(th, share);
        let time = h_flex()
            .w(px(time_w))
            .flex_none()
            .justify_end()
            .when(show_bar, |d| d.pl(px(16.0)))
            .when(show_bar, |d| {
                d.child(
                    div()
                        .w(px(40.0))
                        .h(px(5.0))
                        .rounded(px(2.0))
                        .bg(th.grid_line)
                        .child(div().h_full().rounded(px(2.0)).when(share > 0.0, |b| b.w(px((40.0 * share).max(2.0))).bg(bar_c))),
                )
            })
            .child(div().flex_1().flex().justify_end().text_color(if faded { th.faint } else { th.muted }).child(own))
            .child(div().w(px(42.0)).flex_none().flex().justify_end().text_color(if share >= 0.2 { bar_c } else { th.faint }).child(format!("{:.0}%", share * 100.0)));
        right = right.child(time);

        let line = h_flex().absolute().left(px(cx0)).right(px(PAD)).top(px(line1 - 9.0)).h(px(18.0)).gap(px(8.0)).child(left).child(right);
        row = row.child(line);
        if !n.detail.is_empty() {
            // right of the line down to the children
            let dx = if n.has_children { cx0 + 14.0 } else { cx0 };
            row = row.child(
                div()
                    .absolute()
                    .left(px(dx))
                    .right(px(PAD + time_w + rows_w + est_w + 8.0))
                    .top(px(26.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(theme::mono_font())
                    .text_size(px(10.5))
                    .text_color(th.muted)
                    .child(n.detail.clone()),
            );
        }
        let plan2 = shared.clone();
        let th2 = th.clone();
        row = row.tooltip(move |window, cx| {
            let plan = plan2.clone();
            let th = th2.clone();
            Tooltip::element(move |_, _| node_tooltip(&th, &plan, &plan.nodes[i])).build(window, cx)
        });
        list = list.child(row);
    }
    v_flex()
        .size_full()
        .child(header)
        .child(div().id(("plan", id as usize)).flex_1().min_h_0().overflow_y_scroll().child(list))
        .into_any_element()
}

fn node_tooltip(th: &Theme, plan: &Plan, n: &Node) -> Div {
    let mut d = v_flex().max_w(px(420.0)).gap(px(2.0)).child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", n.title, n.target)));
    for (label, why) in &n.warnings {
        d = d.child(div().mt(px(4.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.warning).child(label.clone())).child(div().child(why.clone()));
    }
    let mut facts: Vec<(String, String)> = Vec::new();
    if plan.analyzed {
        if let (Some(t), Some(s)) = (n.total_ms, n.self_ms) {
            facts.push(("Time with children".into(), ms(t)));
            facts.push(("Time in this step".into(), ms(s)));
        }
        if let Some(l) = n.loops {
            facts.push(("Loops".into(), compact(l)));
        }
    }
    facts.extend(n.props.iter().cloned());
    let mut grid = v_flex().mt(px(4.0)).gap(px(2.0));
    for (k, v) in facts {
        grid = grid.child(
            h_flex()
                .gap(px(10.0))
                .items_start()
                .child(div().w(px(130.0)).flex_none().text_size(px(11.5)).text_color(th.muted).child(k))
                .child(div().flex_1().font_family(theme::mono_font()).text_size(px(11.0)).child(v)),
        );
    }
    d.child(grid)
}
