use super::*;

impl HactoolGui {
    pub(super) fn ticket_hint(&self, cx: &App) -> Option<(u32, SharedString)> {
        let current = self.titlekey.read(cx).text();
        if self.inputs.invalid_title_key {
            let text = match self.blocked_note() {
                Some(note) => format!("Enter exactly 32 hex digits · {note}"),
                None => "Enter exactly 32 hex digits".into(),
            };
            return Some((theme::colors().err, text.into()));
        }
        // A failed ticket stays reported even beside a key typed earlier, which it didn't replace.
        match &self.ticket {
            TicketNote::Found { key, file } if *key == current => {
                Some((theme::colors().subtle, format!("From {file}").into()))
            }
            TicketNote::Personalized(file) => Some((
                theme::colors().warn,
                format!("{file} is personalized to one console, so its key can't be used").into(),
            )),
            TicketNote::Unreadable(msg) => Some((theme::colors().err, msg.clone())),
            TicketNote::Ambiguous(n) if current.is_empty() => Some((
                theme::colors().warn,
                format!("{n} tickets in this folder; pick one with Load ticket").into(),
            )),
            _ => None,
        }
    }

    /// A problem in the options, shown beside the toggle even while they're collapsed.
    pub(super) fn options_alert(&self) -> Option<(u32, &'static str)> {
        if self.inputs.invalid_title_key {
            Some((theme::colors().err, "invalid title key"))
        } else if self.file.is_some() && self.resolved_type().is_none() {
            // hactool's default.
            Some((
                theme::colors().warn,
                "type not detected, so hactool assumes NCA",
            ))
        } else {
            None
        }
    }

    pub(super) fn options_summary(&self, cx: &App) -> String {
        let detected = self.file.as_ref().and_then(|f| f.detected);
        let mut parts = Vec::new();
        match self.intype {
            // Said by the alert instead.
            None if self.file.is_some() && detected.is_none() => {}
            None => parts.push("type: auto".to_string()),
            Some(t) if detected == Some(t) => parts.push(format!("type: {} (detected)", t.label())),
            Some(t) => parts.push(format!("type: {}", t.label())),
        }
        let flags = [
            (self.flags.verify, "verify hashes"),
            (self.flags.raw, "keep raw"),
            (self.flags.dev, "dev keys"),
            (self.flags.listromfs, "list RomFS"),
            (
                !self.inputs.invalid_title_key && !self.titlekey.read(cx).text().is_empty(),
                "title key",
            ),
        ];
        parts.extend(
            flags
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, name)| name.to_string()),
        );
        parts.join(" · ")
    }

    pub(super) fn render_file_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = focusable(div().id("file-card"))
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(if self.compact { 44. } else { 72. }))
            .px_4()
            .rounded(px(ui::PANEL_RADIUS))
            .border_1()
            .border_color(rgb(theme::colors().border))
            .bg(rgb(theme::colors().panel))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::colors().field)))
            .drag_over::<ExternalPaths>(|s, _, _, _| {
                s.border_color(rgb(theme::colors().accent))
                    .bg(rgb(theme::colors().drop_target))
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse_file(cx)));

        let Some(file) = &self.file else {
            return card.border_dashed().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child("Drop a file here, or click to browse")
                    .when(!self.compact, |d| {
                        d.child(
                            div()
                                .text_center()
                                .text_size(px(ui::SMALL_TEXT))
                                .text_color(rgb(theme::colors().muted))
                                .child(
                                    "NSP · XCI · NCA · RomFS · HFS0 · NPDM · KIP1 · INI1 · NSO0 · \
                                     NAX0 · Save · Package1/2 · BOOT0",
                                ),
                        )
                    }),
            );
        };

        card.child(
            div()
                .size(px(if self.compact { 28. } else { 42. }))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(rgb(theme::colors().field))
                .text_color(rgb(theme::colors().accent))
                .text_size(px(if self.compact { 9. } else { 11. }))
                .font_weight(FontWeight::BOLD)
                .child(file.ext.clone()),
        )
        .child(
            div()
                .id("file-name")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                // Here rather than on the card, so the close button can have its own.
                .tooltip(tooltip(file.path.display().to_string()))
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(file.name.clone()),
                )
                .when(!self.compact, |d| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(ui::SMALL_TEXT))
                            .text_color(rgb(theme::colors().muted))
                            .child(file.dir.clone()),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .text_color(rgb(theme::colors().subtle))
                .child(file.size.clone()),
        )
        .child(
            button("clear-file", "✕", ButtonStyle::Ghost, !self.running())
                .size(px(ui::CONTROL_H))
                .text_size(px(14.))
                .tooltip(tooltip("Close file"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.clear_file(cx);
                })),
        )
    }

    pub(super) fn render_field_row(
        &self,
        name: &'static str,
        input: &Entity<TextInput>,
        hint: Option<(u32, SharedString)>,
        browse_label: &'static str,
        on_browse: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label(name))
                    .child(input.clone())
                    .child(
                        button(name, browse_label, ButtonStyle::Secondary, true).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| on_browse(this, cx)),
                        ),
                    ),
            )
            .when_some(hint, |d, (color, text)| {
                d.child(
                    div()
                        .pl(px(ui::FIELD_INDENT))
                        .text_size(px(ui::SMALL_TEXT))
                        .text_color(rgb(color))
                        .child(text),
                )
            })
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let options_toggle = focusable(div().id("options-toggle"))
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            // Keeps the text on the label column despite the focus-ring padding.
            .ml(px(-5.))
            .px_1()
            .rounded(px(ui::RADIUS))
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .text_color(rgb(theme::colors().subtle))
            .hover(|s| s.text_color(rgb(theme::colors().text)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.show_options = !this.show_options;
                cx.notify();
            }))
            .child(if self.show_options {
                "▾  Options"
            } else {
                "▸  Options"
            })
            .when_some(self.options_alert(), |d, (color, text)| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(ui::SMALL_TEXT))
                        .text_color(rgb(color))
                        .child(text),
                )
            })
            .child(
                div()
                    .truncate()
                    .text_size(px(ui::SMALL_TEXT))
                    .text_color(rgb(theme::colors().muted))
                    .child(self.options_summary(cx)),
            );

        let run_button = |id, label, style, extract: bool| {
            let blocker = self.blocker(extract, cx);
            button(id, label, style, blocker.is_none())
                .when_some(blocker, |b, why| b.tooltip(tooltip(why)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.run(extract, cx)))
        };
        let actions = if self.running() {
            div().child(
                button("stop", "Stop", ButtonStyle::Secondary, true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.stop(cx))),
            )
        } else {
            div()
                .flex()
                .gap_2()
                .child(run_button(
                    "inspect",
                    "Inspect",
                    ButtonStyle::Secondary,
                    false,
                ))
                .child(run_button("extract", "Extract", ButtonStyle::Primary, true))
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(options_toggle)
            .child(actions)
    }

    pub(super) fn render_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let detected = self.file.as_ref().and_then(|f| f.detected);
        let choices = std::iter::once(None).chain(FileType::ALL.map(Some));
        let types = choices.enumerate().map(|(i, ty)| {
            chip(
                ("type", i),
                ty.map_or("Auto", FileType::label),
                self.intype == ty,
            )
            .when(ty.is_some() && detected == ty && self.intype != ty, |c| {
                c.border_dashed().border_color(rgb(theme::colors().accent))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.intype = ty;
                cx.notify();
            }))
        });

        // Each hint ends with hactool's own option, for those who know it.
        macro_rules! flag {
            ($label:literal, $field:ident, $hint:literal) => {
                chip($label, $label, self.flags.$field)
                    .tooltip(tooltip($hint))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.flags.$field = !this.flags.$field;
                        cx.notify();
                    }))
            };
        }

        let row = |name: &'static str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(label(name))
        };

        let content = div()
            .id("options")
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .p_3()
            .overflow_y_scroll()
            .track_scroll(&self.options_scroll)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .child(label("Type").pt(px(3.)))
                    .child(div().flex().flex_1().flex_wrap().gap_1().children(types)),
            )
            .child(
                row("Flags").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(flag!(
                            "Verify hashes",
                            verify,
                            "Check hashes and signatures while reading the file (-y)"
                        ))
                        .child(flag!(
                            "Keep raw",
                            raw,
                            "Save data as stored, without unpacking it (-r)"
                        ))
                        .child(flag!(
                            "Dev keys",
                            dev,
                            "Decrypt with development keys instead of retail ones (-d)"
                        ))
                        .child(flag!(
                            "List RomFS",
                            listromfs,
                            "List the files in RomFS; Extract then lists them instead of \
                             saving them (--listromfs)"
                        )),
                ),
            )
            .child(div().flex_none().child(self.render_field_row(
                "Title key",
                &self.titlekey,
                self.ticket_hint(cx),
                // It reads the key from a ticket rather than taking a path.
                "Load ticket",
                |this, cx| {
                    this.pick_path(
                        false,
                        "Use ticket",
                        |this, path, cx| this.use_ticket(&path, cx),
                        cx,
                    )
                },
                cx,
            )));

        // Shrinks and scrolls in a short window, so the results keep their room.
        div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(theme::colors().panel))
            .border_1()
            .border_color(rgb(theme::colors().border))
            .child(content)
            .children(self.scrollbar(
                "options-thumb",
                self.options_scroll.clone(),
                Axis::Vertical,
                cx,
            ))
    }

    /// What a missing keyset or invalid title key blocks for the open file.
    fn blocked_note(&self) -> Option<String> {
        self.file.as_ref()?;
        Some(match self.keyless_type() {
            Some(t) => format!(
                "Extract is blocked, but {} can be inspected without keys",
                t.label()
            ),
            None => "Inspect and Extract are blocked".into(),
        })
    }

    /// The file's type, if hactool can inspect it without keys.
    fn keyless_type(&self) -> Option<FileType> {
        self.resolved_type().filter(|t| t.inspects_without_keys())
    }

    pub(super) fn keys_hint(&self, keys: &str) -> Option<(u32, SharedString)> {
        let keyless = self.keyless_type().map(FileType::label);
        if self.inputs.missing_keyset {
            let text = match self.blocked_note() {
                Some(note) => format!("Keyset file not found · {note}"),
                None => "Keyset file not found".into(),
            };
            return Some((theme::colors().err, text.into()));
        }
        if keys.is_empty() {
            return Some(match keyless {
                Some(f) => (
                    theme::colors().subtle,
                    format!("No keyset needed to inspect {f}").into(),
                ),
                None => (
                    theme::colors().warn,
                    "No keyset: encrypted content can't be decrypted".into(),
                ),
            });
        }
        None
    }

    pub(super) fn render_occupied(
        &self,
        occupied: &Occupied,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let max = if self.compact { 16 } else { 28 };
        let name = ellipsize(&file_name(&occupied.path), max);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when(!self.compact, |d| d.pl(px(ui::FIELD_INDENT)))
            .child(
                div()
                    .id("occupied")
                    .text_color(rgb(theme::colors().warn))
                    .tooltip(tooltip(occupied.path.display().to_string()))
                    .child(if self.compact {
                        format!("{name} isn't empty.")
                    } else {
                        format!("{name} already contains files.")
                    }),
            )
            .when_some(occupied.sibling.as_deref(), |d, sibling| {
                d.child(
                    button(
                        "fresh",
                        format!("Extract to {}", ellipsize(&file_name(sibling), max)),
                        ButtonStyle::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start(true, Destination::Sibling, cx)
                    })),
                )
            })
            .child(
                button("reuse", "Extract here anyway", ButtonStyle::Ghost, true)
                    .tooltip(tooltip(
                        "Keeps the files already there, but overwrites any with the same names",
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start(true, Destination::Reuse, cx)
                    })),
            )
            .child(
                button("cancel-occupied", "Cancel", ButtonStyle::Ghost, true).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.occupied = None;
                        cx.notify();
                    }),
                ),
            )
    }
}
