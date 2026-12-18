use super::*;

impl HactoolGui {
    pub(super) fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.log.is_empty() {
            let mut shortcuts = vec![
                (format!("{MOD_KEY}+O"), "open a file".to_string()),
                (format!("{MOD_KEY}+V"), "paste a file path".into()),
                (format!("{MOD_KEY}+I"), "inspect contents".into()),
                (
                    format!("{MOD_KEY}+E"),
                    format!("extract (or {MOD_KEY}+Enter)"),
                ),
                ("Esc".into(), "stop (twice while extracting)".into()),
            ];
            // Those for results, which a short window has no room to list.
            if !self.compact {
                shortcuts.push((format!("{MOD_KEY}+F"), "filter the results".into()));
                shortcuts.push((format!("{MOD_KEY}+L"), "clear the results".into()));
            }
            return panel()
                .min_h(px(RESULTS_MIN_H))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_size(px(ui::SMALL_TEXT))
                        .text_color(rgb(theme::colors().muted))
                        .children(shortcuts.into_iter().map(|(keys, what)| {
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(70.))
                                        .flex()
                                        .justify_end()
                                        .text_color(rgb(theme::colors().subtle))
                                        .child(keys),
                                )
                                .child(what)
                        })),
                );
        }

        let body = match self.view {
            View::Summary => self.render_summary(cx).into_any_element(),
            View::Log => self.render_log(cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(RESULTS_MIN_H))
            .gap_1()
            .child(self.render_results_header(cx))
            .child(body)
    }

    pub(super) fn render_results_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = ui::count(self.summary.files.len() as u64, "file");
        let detail = match self.view {
            // "N of M" only while a filter hides some.
            View::Summary if !self.summary.files.is_empty() => {
                if self.filter.read(cx).text().is_empty() {
                    files
                } else {
                    format!("{} of {files}", self.visible_files.len())
                }
            }
            View::Summary if self.summary.files_unlisted() => {
                "hactool doesn't list files for archives this large; extract to see them".into()
            }
            View::Summary => String::new(),
            View::Log if self.visible_log.is_some() => {
                format!(
                    "{} of {}",
                    ui::thousands(self.log_rows() as u64),
                    ui::count(self.log.len() as u64, "line")
                )
            }
            View::Log => ui::count(self.log.len() as u64, "line"),
        };
        let copy_label = match self.view {
            _ if self.selected_line().is_some() => "Copy line",
            View::Summary => "Copy summary",
            View::Log => "Copy log",
        };
        let view_tab = |id, label, view| {
            tab(id, label, self.view == view).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.view = view;
                    cx.notify();
                },
            ))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .map(|d| {
                if self.summary.is_empty() {
                    // A lone view is a heading, not a switch.
                    d.child(div().px(px(11.)).text_size(px(ui::SMALL_TEXT)).child("Log"))
                } else {
                    d.child(view_tab("view-summary", "Summary", View::Summary))
                        .child(view_tab("view-log", "Log", View::Log))
                }
            })
            .child(
                div()
                    .id("results-note")
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .text_size(px(ui::SMALL_TEXT))
                    .text_color(rgb(theme::colors().muted))
                    // In full, for when a narrow window cuts it off.
                    .when(!detail.is_empty(), |d| d.tooltip(tooltip(detail.clone())))
                    .child(detail),
            )
            .child(
                button(
                    "copy-view",
                    self.copied_label("view", copy_label),
                    ButtonStyle::Ghost,
                    true,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_view(cx))),
            )
            .child(
                button("clear", "Clear", ButtonStyle::Ghost, !self.running())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_log(cx))),
            )
    }

    /// A metadata row; clicking the value copies it.
    fn metadata_row(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Wide enough for "Number of files" and partition names.
        const LABEL_COL_W: f32 = 150.;
        let row = &self.summary.rows[i];
        let id: SharedString = format!("row-{i}").into();
        let copied = self.copied.as_ref() == Some(&id);
        let value = row.value.clone();
        div()
            .w_full()
            .h(px(22.))
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(LABEL_COL_W))
                    .flex_none()
                    .truncate()
                    .text_color(rgb(theme::colors().subtle))
                    .child(row.label.clone()),
            )
            .child(
                div()
                    .id(id.clone())
                    .min_w_0()
                    .truncate()
                    .px_1()
                    .rounded(px(ui::RADIUS))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme::colors().field)))
                    // Gone once copied, so it doesn't cover the confirmation.
                    .when(!copied, |d| d.tooltip(tooltip("Click to copy")))
                    .child(row.value.clone())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.copy(id.clone(), value.clone(), cx)
                    })),
            )
            .when(copied, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(ui::SMALL_TEXT))
                        .text_color(rgb(theme::colors().ok))
                        .child("Copied"),
                )
            })
    }

    pub(super) fn render_summary(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.summary.files.is_empty() {
            return panel()
                .p_2()
                .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .child(
                            uniform_list(
                                "info-summary",
                                self.summary.rows.len(),
                                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                    range.map(|i| this.metadata_row(i, cx)).collect()
                                }),
                            )
                            .track_scroll(&self.rows_scroll)
                            .size_full(),
                        )
                        .children(self.scrollbar(
                            "rows-thumb",
                            self.rows_scroll.0.borrow().base_handle.clone(),
                            Axis::Vertical,
                            cx,
                        )),
                );
        }

        let query = self.filter.read(cx).text();
        let has_verification = self.summary.files.iter().any(|f| f.verification.is_some());
        let (sort_label, sort_hint) = match self.size_order {
            SizeOrder::Listed => ("Size ↕", "In hactool's order; click to sort largest first"),
            SizeOrder::Largest => ("Size ↓", "Largest first; click for smallest first"),
            SizeOrder::Smallest => ("Size ↑", "Smallest first; click for hactool's order"),
        };

        let metadata = if self.compact {
            // Full list in the tooltip.
            let pairs: Vec<String> = self
                .summary
                .rows
                .iter()
                .map(|r| format!("{} {}", r.label, r.value))
                .collect();
            div()
                .id("info-rows")
                .flex_none()
                .px_1()
                .truncate()
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::colors().subtle))
                .tooltip(tooltip(pairs.join("\n")))
                .child(pairs.join(" · "))
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_none()
                .child(
                    div()
                        .id("info-rows")
                        .max_h(px(112.))
                        .overflow_y_scroll()
                        .track_scroll(&self.meta_scroll)
                        .px_1()
                        .children((0..self.summary.rows.len()).map(|i| self.metadata_row(i, cx))),
                )
                .children(self.scrollbar(
                    "meta-thumb",
                    self.meta_scroll.clone(),
                    Axis::Vertical,
                    cx,
                ))
                .into_any_element()
        };

        let sort = focusable(
            div()
                .id("sort-size")
                .w(px(SIZE_COL_W))
                .flex()
                .flex_none()
                .justify_end()
                .px_1()
                .rounded(px(ui::RADIUS))
                .border_1()
                .border_color(transparent_black())
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::colors().muted))
                .cursor_pointer()
                .when(self.size_order != SizeOrder::Listed, |d| {
                    d.text_color(rgb(theme::colors().accent))
                })
                .hover(|s| {
                    s.text_color(rgb(theme::colors().text))
                        .bg(rgb(theme::colors().field))
                })
                .tooltip(tooltip(sort_hint)),
        )
        .child(sort_label)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.size_order = this.size_order.next();
            this.refilter(cx);
        }));

        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(self.filter.clone())
            .when(!query.is_empty(), |d| {
                d.child(
                    button("clear-filter", "Clear filter", ButtonStyle::Ghost, true)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_filter(cx))),
                )
            });

        // Compact: no column header; sorting sits beside the filter.
        let (filter, header) = if self.compact {
            (filter.child(sort), None)
        } else {
            let header = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .h(px(24.))
                .px_1()
                .border_b_1()
                .border_color(rgb(theme::colors().border))
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::colors().muted))
                .child(div().flex_1().min_w_0().child("Path"))
                .child(sort)
                .when(has_verification, |d| {
                    d.child(div().w(px(HASH_COL_W)).child("Hash"))
                })
                .child(div().w(px(COPY_COL_W)));
            (filter, Some(header))
        };

        let table = if self.visible_files.is_empty() {
            div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(rgb(theme::colors().subtle))
                .child(format!("No files match “{query}”"))
                .child(
                    button(
                        "clear-filter-empty",
                        "Clear filter",
                        ButtonStyle::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_filter(cx))),
                )
                .into_any_element()
        } else {
            let list = uniform_list(
                "files",
                self.visible_files.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    this.visible_files[range]
                        .iter()
                        .map(|&i| {
                            let file = &this.summary.files[i];
                            let copy_id: SharedString = format!("path-{i}").into();
                            let path = file.path.clone();
                            div()
                                .w_full()
                                .h(px(26.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_1()
                                .rounded(px(ui::RADIUS))
                                .hover(|s| s.bg(rgb(theme::colors().field)))
                                .child(path_cell(&file.path))
                                .child(
                                    div()
                                        .w(px(SIZE_COL_W))
                                        .flex()
                                        .justify_end()
                                        .px_1()
                                        .text_color(rgb(theme::colors().subtle))
                                        .child(human_size(file.size)),
                                )
                                .when(has_verification, |d| {
                                    d.child(
                                        div()
                                            .w(px(HASH_COL_W))
                                            .text_size(px(ui::SMALL_TEXT))
                                            .text_color(rgb(match file.verification {
                                                Some("GOOD") => theme::colors().ok,
                                                Some(_) => theme::colors().err,
                                                None => theme::colors().muted,
                                            }))
                                            .child(file.verification.unwrap_or("—")),
                                    )
                                })
                                .child(
                                    div().w(px(COPY_COL_W)).flex().justify_end().child(
                                        button(
                                            ("copy-path", i),
                                            this.copied_label(&copy_id, "Copy path"),
                                            ButtonStyle::Ghost,
                                            true,
                                        )
                                        // One stop per row would bury the rest; "Copy
                                        // summary" copies the filtered paths.
                                        .tab_stop(false)
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.copy(copy_id.clone(), path.clone(), cx)
                                            }),
                                        ),
                                    ),
                                )
                        })
                        .collect()
                }),
            );
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list.track_scroll(&self.files_scroll).size_full())
                .children(self.scrollbar(
                    "files-thumb",
                    self.files_scroll.0.borrow().base_handle.clone(),
                    Axis::Vertical,
                    cx,
                ))
                .into_any_element()
        };

        panel()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .when(!self.summary.rows.is_empty(), |d| d.child(metadata))
            .child(filter)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(header)
                    .child(table),
            )
    }

    /// A draggable thumb over the right or bottom edge of a scrolled area, if it overflows: a
    /// thin pill that widens while hovered or dragged, in a wider strip that takes the clicks.
    pub(super) fn scrollbar(
        &self,
        id: &'static str,
        handle: ScrollHandle,
        axis: Axis,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const STRIP: f32 = 10.;
        const THIN: f32 = 4.;
        const WIDE: f32 = 8.;
        const INSET: f32 = 2.;
        let (start, len) = ui::scroll_thumb(&handle, axis)?;
        let dragging = self.scroll_drag.as_ref().is_some_and(|d| d.id == id);
        let (idle, active) = (theme::colors().thumb, theme::colors().subtle);
        // An id, as gpui tracks hover only for elements with one.
        let pill = div()
            .id("pill")
            .rounded_full()
            .bg(rgb(if dragging { active } else { idle }));
        let thickness = px(if dragging { WIDE } else { THIN });
        let pill = match axis {
            Axis::Vertical => pill
                .h_full()
                .w(thickness)
                .group_hover(id, move |s| s.w(px(WIDE)).bg(rgb(active))),
            Axis::Horizontal => pill
                .w_full()
                .h(thickness)
                .group_hover(id, move |s| s.h(px(WIDE)).bg(rgb(active))),
        };
        // Aligned to the edge, so the pill widens inward.
        let strip = div().id(id).group(id).absolute().flex();
        let strip = match axis {
            Axis::Vertical => strip
                .top(start)
                .right(px(INSET))
                .w(px(STRIP))
                .h(len)
                .justify_end(),
            Axis::Horizontal => strip
                .left(start)
                .bottom(px(INSET))
                .h(px(STRIP))
                .w(len)
                .flex_col()
                .justify_end(),
        };
        Some(strip.child(pill).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let grab = e.position.along(axis) - handle.bounds().origin.along(axis) - start;
                this.scroll_drag = Some(ThumbDrag {
                    id,
                    handle: handle.clone(),
                    axis,
                    grab,
                });
            }),
        ))
    }

    pub(super) fn render_log(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.log_rows();
        let filtered = self.visible_log.is_some();
        // The list sizes its scroll width from one line. Bytes approximate the monospace width.
        let widest = (0..rows).max_by_key(|&row| self.log[self.log_index(row)].text.len());

        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(self.log_filter.clone())
            .child(
                chip("problems-only", "Warnings & errors", self.problems_only).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.problems_only = !this.problems_only;
                        this.refilter_log(cx);
                    }),
                ),
            )
            .when(filtered, |d| {
                d.child(
                    button("clear-log-filter", "Clear filter", ButtonStyle::Ghost, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.clear_log_filter(cx)),
                    ),
                )
            });

        let lines = if rows == 0 {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(rgb(theme::colors().subtle))
                .child("No lines match")
                .into_any_element()
        } else {
            uniform_list(
                "log",
                rows,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|row| {
                            let ix = this.log_index(row);
                            let line = &this.log[ix];
                            let color = match line.kind {
                                LineKind::Cmd => theme::colors().accent,
                                LineKind::Out => theme::colors().text,
                                LineKind::Warn => theme::colors().warn,
                                LineKind::Err => theme::colors().err,
                            };
                            let selected = this.highlight == Some(ix);
                            div()
                                .id(("log-line", ix))
                                .h(px(18.))
                                .flex()
                                .gap_2()
                                .px_1()
                                .whitespace_nowrap()
                                .text_color(rgb(color))
                                .cursor_pointer()
                                .map(|d| {
                                    if selected {
                                        d.bg(rgb(theme::colors().accent_tint))
                                    } else {
                                        d.hover(|s| s.bg(rgb(theme::colors().field)))
                                    }
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.highlight = (!selected).then_some(ix);
                                    cx.notify();
                                }))
                                .child(line.text.clone())
                                .when(line.repeats > 1, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(theme::colors().muted))
                                            .child(format!("×{}", line.repeats)),
                                    )
                                })
                        })
                        .collect()
                }),
            )
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(widest)
            .track_scroll(&self.log_scroll)
            .size_full()
            .into_any_element()
        };

        panel()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(filter)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // The horizontal scrollbar's strip, so it never covers the last line.
                    .pb(px(12.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(ui::SMALL_TEXT))
                    .child(lines)
                    .children(self.scrollbar(
                        "log-thumb",
                        self.log_scroll.0.borrow().base_handle.clone(),
                        Axis::Vertical,
                        cx,
                    ))
                    .children(self.scrollbar(
                        "log-thumb-x",
                        self.log_scroll.0.borrow().base_handle.clone(),
                        Axis::Horizontal,
                        cx,
                    )),
            )
            .when(rows > 0 && !self.log_at_bottom(), |d| {
                d.child(
                    div().absolute().bottom(px(22.)).right(px(16.)).child(
                        button(
                            "jump-latest",
                            "Jump to latest ↓",
                            ButtonStyle::Secondary,
                            true,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.jump_to_latest();
                                cx.notify();
                            },
                        )),
                    ),
                )
            })
    }

    pub(super) fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (color, text) = match &self.status {
            Status::Idle => (theme::colors().muted, "Ready".to_string()),
            Status::Running(active) => {
                let time = ui::duration(active.start.elapsed());
                let saved = ui::thousands(active.saved);
                let text = match (&active.out, active.total) {
                    (None, _) => format!("Inspecting… {time}"),
                    (Some(_), Some(total)) => {
                        format!(
                            "Extracting… {saved} of {} · {time}",
                            ui::count(total, "file")
                        )
                    }
                    (Some(_), None) if active.saved > 0 => {
                        format!("Extracting… {saved} saved · {time}")
                    }
                    (Some(_), None) => format!("Extracting… {time}"),
                };
                (theme::colors().accent, text)
            }
            Status::Finished {
                elapsed, outcome, ..
            } => match outcome {
                Outcome::Ok => (
                    theme::colors().ok,
                    format!("Finished in {}", ui::duration(*elapsed)),
                ),
                Outcome::Errors(1) => (
                    theme::colors().warn,
                    format!("Finished with 1 error in {}", ui::duration(*elapsed)),
                ),
                Outcome::Errors(n) => (
                    theme::colors().warn,
                    format!("Finished with {n} errors in {}", ui::duration(*elapsed)),
                ),
                Outcome::Failed(Some(code)) => {
                    (theme::colors().err, format!("Failed with exit code {code}"))
                }
                Outcome::Failed(None) => (theme::colors().err, "Failed".to_string()),
                Outcome::Stopped => (theme::colors().warn, "Stopped".to_string()),
            },
        };

        let progress = match &self.status {
            Status::Running(ActiveJob {
                saved,
                total: Some(total),
                ..
            }) if *total > 0 => Some((*saved as f32 / *total as f32).min(1.)),
            _ => None,
        };

        let (error, open) = match &self.status {
            Status::Finished {
                outcome,
                out,
                has_output,
                first_error,
                ..
            } => {
                let ok = matches!(outcome, Outcome::Ok);
                let error = first_error.filter(|_| !ok);
                let open = out.clone().filter(|_| ok || *has_output).map(|out| {
                    let label = if ok {
                        "Open folder"
                    } else {
                        "Open partial output"
                    };
                    (out, label)
                });
                (error, open)
            }
            _ => (None, None),
        };

        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .min_h(px(32.))
            .px_4()
            .border_t_1()
            .border_color(rgb(theme::colors().border))
            .bg(rgb(theme::colors().panel))
            .text_size(px(ui::SMALL_TEXT))
            // Along the top edge, the full width, so it neither crowds the text nor moves.
            .when_some(progress, |d, done| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-1.))
                        .left_0()
                        .h(px(2.))
                        .w(relative(done))
                        .bg(rgb(theme::colors().accent)),
                )
            })
            .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(color)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme::colors().subtle))
                            .child(text),
                    )
                    .when_some(self.notice.as_ref(), |d, notice| {
                        d.child(
                            div()
                                .id("notice")
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(if notice.error {
                                    theme::colors().err
                                } else {
                                    theme::colors().warn
                                }))
                                .tooltip(tooltip(notice.text.clone()))
                                .child(notice.text.clone()),
                        )
                    })
                    .when_some(error, |d, ix| {
                        d.child(
                            div()
                                .id("first-error")
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::colors().err))
                                .tooltip(tooltip(self.log[ix].text.clone()))
                                .child(self.log[ix].text.clone()),
                        )
                    }),
            )
            .when(self.notice.as_ref().is_some_and(|n| n.error), |d| {
                d.child(
                    button("dismiss-notice", "Dismiss", ButtonStyle::Ghost, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.notice = None;
                            cx.notify();
                        }),
                    ),
                )
            })
            .when_some(error, |d, ix| {
                d.child(
                    button("show-error", "Show in log", ButtonStyle::Ghost, true).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.show_log_line(ix, cx)),
                    ),
                )
            })
            .when_some(open, |d, (out, label)| {
                d.child(
                    div()
                        .id("out-name")
                        .min_w_0()
                        .max_w(px(220.))
                        .truncate()
                        .text_color(rgb(theme::colors().muted))
                        .tooltip(tooltip(out.display().to_string()))
                        .child(file_name(&out)),
                )
                .child(
                    button("open-out", label, ButtonStyle::Ghost, true)
                        .on_click(move |_, _, cx| cx.open_with_system(&out)),
                )
            })
    }
}

/// Dims the partition prefix (e.g. `secure:/`) and truncates only the name.
fn path_cell(path: &str) -> impl IntoElement {
    let (prefix, name) = match path.rfind('/') {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    };
    div()
        .id(SharedString::from(format!("path:{path}")))
        .flex()
        .flex_1()
        .min_w_0()
        .font_family(theme::MONO_FONT)
        .text_size(px(ui::SMALL_TEXT))
        .tooltip(tooltip(path.to_string()))
        .child(
            div()
                .flex_none()
                .text_color(rgb(theme::colors().muted))
                .child(prefix.to_string()),
        )
        .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
}

fn panel() -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .rounded(px(ui::PANEL_RADIUS))
        .bg(rgb(theme::colors().panel))
        .border_1()
        .border_color(rgb(theme::colors().border))
}
