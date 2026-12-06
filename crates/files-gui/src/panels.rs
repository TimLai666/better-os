//! The operation center panel and the modal dialogs.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::{ActiveTheme, IconName, h_flex, v_flex};

use crate::app::FilesApp;
use crate::drives::DriveText as _;
use crate::i18n::{copy, resolution_label};
use crate::opcenter::{ConflictPrompt, JobRow};
use crate::session::PendingDialog;
use files_operations::Resolution;

impl FilesApp {
    /// The panel listing every job the shared engine knows about, in the
    /// Fluent kit: a card per job with a `ProgressBar` and standard buttons.
    pub(crate) fn operation_center(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use better_ui::fluent::{self, BODY, BODY_STRONG, CAPTION, button::Button as KitButton};
        use gpui_component::IconName;
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let rows = self.session.job_rows();
        let finished: Vec<JobRow> = self.session.finished.rows().into_iter().cloned().collect();
        let interrupted = self.session.interrupted.list();
        let no_interrupted = interrupted.is_empty();
        let this = cx.entity().downgrade();

        let width = self.pane_edge_width(crate::render::PaneEdgeKind::Operations);
        let edge = self.pane_edge(crate::render::PaneEdgeKind::Operations, window, cx);
        let follow = self.follow_edge(crate::render::PaneEdgeKind::Operations, cx);
        let clear = {
            let this = cx.entity().downgrade();
            KitButton::subtle("operations-clear", c.clear_finished).on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.clear_finished();
                    cx.notify();
                });
            })
        };
        let list = v_flex()
            .id("operation-center-list")
            .size_full()
            .gap(px(8.0))
            .p(px(12.0))
            .overflow_y_scroll();
        let panel = div()
            .id("operation-center")
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            // The panel can reach the window's bottom trailing corner: its
            // fill and edge follow the corner and its list stays inside it
            // (ticket 141). The edge's width stays in the layout.
            .border_l_1()
            .border_color(gpui::transparent_black())
            .child(
                better_ui::window_chrome::corner_fill(p.window_background).border(
                    gpui::Edges {
                        left: px(1.0),
                        ..gpui::Edges::default()
                    },
                    p.divider,
                ),
            )
            .on_drag_move(follow);
        let list = list
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .child(fluent::label(c.jobs_panel, BODY_STRONG, p.text_primary).flex_1())
                    .child(
                        KitButton::icon_button("operations-close", IconName::Close, c.close)
                            .on_click(move |_window, cx| {
                                let _ = this.update(cx, |app, cx| {
                                    app.session.operations_open = false;
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .when(!interrupted.is_empty(), |panel| {
                panel.child(fluent::label(
                    c.interrupted_heading,
                    CAPTION,
                    p.text_secondary,
                ))
            })
            .children(
                interrupted
                    .into_iter()
                    .map(|job| self.interrupted_card(job, cx)),
            )
            .when(
                rows.is_empty() && finished.is_empty() && no_interrupted,
                |panel| panel.child(fluent::label(c.no_operations, BODY, p.text_secondary)),
            )
            .children(rows.into_iter().map(|row| self.job_card(row, cx)))
            .when(!finished.is_empty(), |panel| {
                panel.child(
                    h_flex()
                        .w_full()
                        .pt(px(8.0))
                        .items_center()
                        .child(
                            fluent::label(c.completed_this_session, CAPTION, p.text_secondary)
                                .flex_1(),
                        )
                        .child(clear),
                )
            })
            .children(finished.into_iter().map(|row| self.finished_card(row, cx)));
        panel
            // Its cards keep 12px from the sides and the list's own 12px
            // padding ends its scroll extent above the curve.
            .child(better_ui::window_chrome::corner_clip(px(12.0), list))
            .child(edge)
            .into_any_element()
    }

    /// A copy or move an earlier run did not finish: where it was going,
    /// what is left, Resume and Dismiss.
    fn interrupted_card(
        &self,
        job: crate::interrupted::InterruptedJob,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use better_ui::fluent::{self, BODY_STRONG, CAPTION, button::Button as KitButton};
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let folder = job
            .destination
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| job.destination.to_string_lossy().into_owned());
        let title = if job.moving {
            c.interrupted_move
        } else {
            c.interrupted_copy
        }
        .replace("{folder}", &folder);
        let id = job.id;
        let resume = {
            let this = cx.entity().downgrade();
            KitButton::accent(
                SharedString::from(format!("interrupted-resume-{id}")),
                c.interrupted_resume,
            )
            .on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.resume_interrupted(id);
                    cx.notify();
                });
            })
        };
        let dismiss = {
            let this = cx.entity().downgrade();
            KitButton::standard(
                SharedString::from(format!("interrupted-dismiss-{id}")),
                c.interrupted_dismiss,
            )
            .on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.dismiss_interrupted(id);
                    cx.notify();
                });
            })
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .p(px(12.0))
            .rounded(fluent::radius::MD)
            .bg(p.card)
            .border_1()
            .border_color(p.card_stroke)
            .child(fluent::label(title, BODY_STRONG, p.text_primary).truncate())
            .child(fluent::label(
                c.interrupted_remaining
                    .replace("{count}", &job.remaining.to_string()),
                CAPTION,
                p.text_secondary,
            ))
            .child(h_flex().gap(px(8.0)).child(resume).child(dismiss))
            .into_any_element()
    }

    fn job_card(&self, row: JobRow, cx: &mut Context<Self>) -> AnyElement {
        use better_ui::fluent::{
            self, BODY_STRONG, CAPTION,
            button::Button as KitButton,
            progress::{Progress, ProgressBar, ProgressStatus},
        };
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let id = row.id;
        // An indeterminate job draws the moving segment rather than a bar at
        // zero: "no total yet" and "nothing done" mean different things.
        let progress = match row.fraction {
            Some(fraction) => Progress::Determinate(fraction.clamp(0.0, 1.0) as f32),
            None => Progress::Indeterminate,
        };
        let status = if !row.failures.is_empty() {
            ProgressStatus::Error
        } else if row.controls.resume {
            ProgressStatus::Paused
        } else {
            ProgressStatus::Running
        };
        let action =
            |key: &'static str,
             label: &'static str,
             accent: bool,
             run: fn(&mut crate::session::FilesSession, files_operations::JobId)| {
                let this = cx.entity().downgrade();
                let button_id = SharedString::from(format!("{key}-{}", id.value()));
                let button = if accent {
                    KitButton::accent(button_id, label)
                } else {
                    KitButton::standard(button_id, label)
                };
                button.on_click(move |_window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        run(&mut app.session, id);
                        cx.notify();
                    });
                })
            };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .p(px(12.0))
            .rounded(fluent::radius::MD)
            .bg(p.card)
            .border_1()
            .border_color(p.card_stroke)
            .child(
                h_flex()
                    .w_full()
                    .child(fluent::label(row.title.clone(), BODY_STRONG, p.text_primary).flex_1())
                    .child(fluent::label(
                        row.state_label.clone(),
                        CAPTION,
                        p.text_secondary,
                    )),
            )
            .child(
                ProgressBar::new(
                    SharedString::from(format!("progress-{}", id.value())),
                    progress,
                )
                .status(status),
            )
            .child(fluent::label(
                {
                    let mut line = format!(
                        "{} · {} · {} {}",
                        row.items_label, row.bytes_label, c.throughput, row.throughput_label,
                    );
                    // With no estimate yet the phrase stands alone ("Remaining"
                    // in front of it read as a broken sentence); a finished job
                    // has none.
                    if row.remaining_label == c.confidence_none {
                        line.push_str(&format!(" · {}", row.remaining_label));
                    } else if !row.remaining_label.is_empty() {
                        line.push_str(&format!(" · {} {}", c.remaining, row.remaining_label));
                    }
                    line
                },
                CAPTION,
                p.text_secondary,
            ))
            .when_some(row.current.clone(), |element, current| {
                element.child(
                    fluent::label(
                        current.to_string_lossy().into_owned(),
                        CAPTION,
                        p.text_secondary,
                    )
                    .truncate(),
                )
            })
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .when(row.controls.pause, |bar| {
                        bar.child(action("pause", c.pause, false, |session, id| {
                            session.pause_job(id)
                        }))
                    })
                    .when(row.controls.resume, |bar| {
                        bar.child(action("resume", c.resume, false, |session, id| {
                            session.resume_job(id)
                        }))
                    })
                    .when(row.controls.cancel, |bar| {
                        bar.child(action("cancel", c.cancel, false, |session, id| {
                            session.cancel_job(id)
                        }))
                    })
                    .when(row.controls.retry, |bar| {
                        bar.child(action("retry", c.retry_failed, true, |session, id| {
                            session.retry_job(id)
                        }))
                    }),
            )
            .when(!row.failures.is_empty(), |element| {
                element.child(
                    v_flex()
                        .gap(px(2.0))
                        .child(fluent::label(
                            format!("{} · {}", c.failures, row.failures.len()),
                            CAPTION,
                            p.critical,
                        ))
                        .children(row.failures.iter().take(5).map(|failure| {
                            fluent::label(
                                format!("{} — {}", failure.path.to_string_lossy(), failure.reason),
                                CAPTION,
                                p.text_secondary,
                            )
                            .truncate()
                        })),
                )
            })
            .when_some(row.conflict.clone(), |element, conflict| {
                element.child(self.conflict_card(conflict, cx))
            })
            .into_any_element()
    }

    /// A finished job, once: its title, how it ended, and a button that
    /// dismisses it. A failed one also says what failed, and offers Retry
    /// when the engine can retry it.
    fn finished_card(&self, row: JobRow, cx: &mut Context<Self>) -> AnyElement {
        use better_ui::fluent::{self, CAPTION, button::Button as KitButton};
        use gpui_component::IconName;
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let id = row.id;
        let dismiss = {
            let this = cx.entity().downgrade();
            KitButton::icon_button(
                SharedString::from(format!("finished-dismiss-{}", id.value())),
                IconName::Close,
                c.dismiss_finished,
            )
            .on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.dismiss_finished(id);
                    cx.notify();
                });
            })
        };
        let retry = row.controls.retry.then(|| {
            let this = cx.entity().downgrade();
            KitButton::standard(
                SharedString::from(format!("finished-retry-{}", id.value())),
                c.retry_failed,
            )
            .on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.retry_job(id);
                    cx.notify();
                });
            })
        });
        let failed = !row.failures.is_empty();
        v_flex()
            .w_full()
            .min_w_0()
            .px(px(8.0))
            .py(px(4.0))
            .gap(px(4.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        fluent::label(row.title.clone(), CAPTION, p.text_secondary)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(fluent::label(
                        format!("{} · {}", row.items_label, row.state_label),
                        CAPTION,
                        if failed { p.critical } else { p.text_secondary },
                    ))
                    .child(dismiss),
            )
            .when(failed, |card| {
                card.children(row.failures.iter().take(5).map(|failure| {
                    fluent::label(
                        format!("{} — {}", failure.path.to_string_lossy(), failure.reason),
                        CAPTION,
                        p.text_secondary,
                    )
                    .w_full()
                    .whitespace_normal()
                }))
            })
            .children(retry.map(|retry| h_flex().child(retry)))
            .into_any_element()
    }

    /// The conflict prompt: the choices, and the switch that applies the next
    /// answer to every remaining conflict of the same kind.
    fn conflict_card(&self, conflict: ConflictPrompt, cx: &mut Context<Self>) -> AnyElement {
        use better_ui::fluent::{self, BODY, BODY_STRONG, CAPTION, button::Button as KitButton};
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let id = conflict.job;
        let apply = self.apply_to_remaining;
        // What the answers do to the one already there, in the words folio's
        // clash dialog uses: nothing is deleted.
        let note = if conflict.choices.contains(&Resolution::Merge) {
            Some(c.conflict_merge_note)
        } else if conflict.choices.contains(&Resolution::Overwrite) {
            Some(c.conflict_replace_note)
        } else {
            None
        };
        let this = cx.entity().downgrade();
        let toggle = this.clone();
        v_flex()
            .w_full()
            .gap(px(8.0))
            .mt(px(8.0))
            .p(px(12.0))
            .rounded(fluent::radius::MD)
            .bg(p.caution_background)
            .border_1()
            .border_color(p.stroke)
            .child(fluent::label(
                c.conflict_needs_a_decision,
                BODY_STRONG,
                p.text_primary,
            ))
            // The clashing name first, then where each one is: long paths
            // keep both ends ("/home/…/Reports"), the part that tells them
            // apart.
            .child(fluent::label(
                conflict
                    .destination
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| conflict.destination.to_string_lossy().into_owned()),
                BODY_STRONG,
                p.text_primary,
            ))
            .child(fluent::label(conflict.title.clone(), BODY, p.text_primary))
            .children(conflict.source.as_ref().map(|source| {
                fluent::label(
                    format!(
                        "{} {}",
                        c.conflict_from,
                        source.parent().unwrap_or(source).to_string_lossy()
                    ),
                    CAPTION,
                    p.text_secondary,
                )
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis_middle()
            }))
            .child(
                fluent::label(
                    format!(
                        "{} {}",
                        c.conflict_into,
                        conflict
                            .destination
                            .parent()
                            .unwrap_or(&conflict.destination)
                            .to_string_lossy()
                    ),
                    CAPTION,
                    p.text_secondary,
                )
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis_middle(),
            )
            .children(note.map(|note| fluent::label(note, CAPTION, p.text_secondary)))
            .child(
                better_ui::fluent::toggle::CheckBox::new(
                    SharedString::from(format!("apply-remaining-{}", id.value())),
                    if apply {
                        better_ui::fluent::toggle::CheckState::Checked
                    } else {
                        better_ui::fluent::toggle::CheckState::Unchecked
                    },
                )
                .label(c.apply_to_remaining)
                .on_change(move |_state, _window, cx| {
                    let _ = toggle.update(cx, |app, cx| {
                        app.apply_to_remaining = !app.apply_to_remaining;
                        cx.notify();
                    });
                }),
            )
            .child(h_flex().gap(px(8.0)).flex_wrap().children(
                conflict.choices.iter().copied().map(|resolution| {
                    let prompt = conflict.clone();
                    let this = this.clone();
                    let button_id =
                        SharedString::from(format!("resolve-{}-{resolution:?}", id.value()));
                    let label = resolution_label(resolution, c);
                    // The answer that keeps both is the safe default, as
                    // in folio; it is the accent button.
                    let button = if resolution == Resolution::Rename {
                        KitButton::accent(button_id, label)
                    } else {
                        KitButton::standard(button_id, label)
                    };
                    button.on_click(move |_window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            let decision = prompt.decision(resolution, app.apply_to_remaining);
                            app.session.resolve_conflict(id, decision);
                            app.apply_to_remaining = false;
                            cx.notify();
                        });
                    })
                }),
            ))
            .into_any_element()
    }

    /// The modal dialogs: a name to type, or a permanent delete to confirm.
    /// The preview pane, on the right of the content area.
    ///
    /// Everything drawn here was produced on the preview worker thread. This
    /// method formats a value; it opens no file and decodes nothing.
    /// The column beside the folder (the preview pane, or the application
    /// details that take its place), with an edge that drags its width
    /// (ticket 118); both share the one width, as they share the slot.
    pub(crate) fn side_slot(
        &mut self,
        inner: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = crate::render::PaneEdgeKind::Preview;
        let width = self.pane_edge_width(kind);
        let edge = self.pane_edge(kind, window, cx);
        let follow = self.follow_edge(kind, cx);
        let p = better_ui::fluent::palette(cx);
        // The slot can reach the window's bottom trailing corner: its fill and
        // edge follow the corner and what is in it stays inside it (ticket
        // 141).
        div()
            .id("side-slot")
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .on_drag_move(follow)
            .child(
                better_ui::window_chrome::corner_fill(p.window_background).border(
                    gpui::Edges {
                        left: px(1.0),
                        ..gpui::Edges::default()
                    },
                    p.divider,
                ),
            )
            // Both columns keep 16px from the sides and end their scroll
            // extent with 16px of padding.
            .child(better_ui::window_chrome::corner_clip(px(16.0), inner))
            .child(edge)
            .into_any_element()
    }

    pub(crate) fn preview_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inner = self.preview_column(window, cx);
        self.side_slot(inner, window, cx)
    }

    /// The preview pane's picture, as a texture made once per picture
    /// (ticket 331): RGBA from the preview worker, swizzled to the BGRA a
    /// `RenderImage` holds. The texture it replaces is given back.
    fn preview_texture(
        &mut self,
        generation: u64,
        image: &files_preview::ImagePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<RenderImage>> {
        if let Some((made, texture)) = &self.preview_picture
            && *made == generation
        {
            return Some(texture.clone());
        }
        let bgra = crate::preview::bgra(&image.rgba);
        let buffer = ::image::RgbaImage::from_raw(image.width, image.height, bgra)?;
        let texture = std::sync::Arc::new(RenderImage::new(vec![::image::Frame::new(buffer)]));
        if let Some((_, old)) = self.preview_picture.replace((generation, texture.clone())) {
            cx.drop_image(old, Some(window));
        }
        Some(texture)
    }

    fn preview_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use better_ui::fluent::{self, BODY, BODY_STRONG, CAPTION};
        let c = crate::i18n::copy(self.locale());
        let p = fluent::palette(cx);
        // The pane's inner width (16px each side), and its size in device
        // pixels, which sets the size pictures are decoded at.
        let inner_width =
            (self.pane_edge_width(crate::render::PaneEdgeKind::Preview) - 32.0).max(1.0);
        self.session
            .preview
            .set_device_width(inner_width * window.scale_factor());
        let mut column = v_flex()
            .id("preview-pane")
            .size_full()
            .flex_shrink_0()
            .h_full()
            .gap(px(8.0))
            .p(px(16.0))
            .overflow_y_scroll()
            .border_l_1()
            // The side slot draws the fill and edge (ticket 141).
            .border_color(gpui::transparent_black())
            .child(fluent::label(c.preview, CAPTION, p.text_secondary));

        // A picture first, the information under it (ticket 331). The place
        // is held by a box while the picture is read (its shape is known only
        // once the worker has read it), and a picture that cannot be shown
        // says why there.
        let picture = match self.session.preview.picture_view(c, inner_width) {
            crate::preview::PictureView::None => None,
            crate::preview::PictureView::Waiting {
                width,
                height,
                text,
            } => Some(
                div()
                    .id("preview-picture")
                    .w(px(width))
                    .h(px(height))
                    .flex_none()
                    .rounded(px(6.0))
                    .bg(p.subtle_fill)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent::label(text, CAPTION, p.text_secondary))
                    .into_any_element(),
            ),
            crate::preview::PictureView::Picture {
                image,
                width,
                height,
                generation,
            } => {
                // Copied only when the picture changed; the texture made
                // from it is kept until then.
                let fresh = self
                    .preview_picture
                    .as_ref()
                    .is_none_or(|(made, _)| *made != generation)
                    .then(|| image.clone());
                let texture = match fresh {
                    Some(image) => self.preview_texture(generation, &image, window, cx),
                    None => self
                        .preview_picture
                        .as_ref()
                        .map(|(_, texture)| texture.clone()),
                };
                texture.map(|texture| {
                    h_flex()
                        .id("preview-picture")
                        .w(px(inner_width))
                        .flex_none()
                        .justify_center()
                        .child(
                            img(ImageSource::Render(texture))
                                .w(px(width))
                                .h(px(height))
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element()
                })
            }
            crate::preview::PictureView::Message(text) => Some(
                div()
                    .id("preview-picture")
                    .w(px(inner_width))
                    .flex_none()
                    .rounded(px(6.0))
                    .bg(p.subtle_fill)
                    .p(px(12.0))
                    .child(fluent::label(text, BODY, p.text_secondary))
                    .into_any_element(),
            ),
        };
        if picture.is_none()
            && let Some((_, old)) = self.preview_picture.take()
        {
            cx.drop_image(old, Some(window));
        }
        column = column.children(picture);

        // The details, as folio's pane has them: what it is, how big, when it
        // changed, what opens it, and for something in the Trash where it
        // came from and when it was deleted.
        if let Some(entry) = self.session.focused_entry().cloned() {
            let names = self.type_names.clone();
            let describe = |mime: &str| names.describe(mime);
            let type_label = crate::content::type_label_named(&entry, c, &describe);
            let row = |label: &'static str, value: String| {
                v_flex()
                    .gap(px(2.0))
                    .child(fluent::label(label, CAPTION, p.text_secondary))
                    .child(fluent::label(value, BODY, p.text_primary))
            };
            column = column
                .child(fluent::label(
                    entry.name.clone(),
                    BODY_STRONG,
                    p.text_primary,
                ))
                .child(row(c.details_type, type_label));
            let size = self.session.size_label(&entry);
            if size.is_value
                || matches!(
                    entry.kind,
                    files_core::EntryKind::Directory | files_core::EntryKind::Application
                )
            {
                column = column.child(row(c.details_size, size.text));
                if let Some(reason) = size.tooltip {
                    column = column.child(fluent::label(reason, CAPTION, p.text_secondary));
                }
            }
            // An application's own data, apart from its size (ticket 128).
            if let files_core::EntryBody::Application(facts) = &entry.body
                && let files_core::ApplicationSize::Known {
                    data: Some(bytes), ..
                } = facts.size
            {
                column = column
                    .child(row(c.app_size_data, crate::format::bytes(bytes)))
                    .child(fluent::label(
                        c.app_size_data_note,
                        CAPTION,
                        p.text_secondary,
                    ));
            }
            match &entry.body {
                files_core::EntryBody::Trashed(facts) => {
                    column = column
                        .child(row(
                            c.details_original_location,
                            facts.original_path.display().to_string(),
                        ))
                        .child(row(
                            c.details_deleted,
                            crate::format::file_time(facts.deleted_at),
                        ));
                }
                _ => {
                    if entry.modified.is_some() {
                        column = column.child(row(
                            c.details_modified,
                            crate::format::file_time(entry.modified),
                        ));
                    }
                    if let Some(app) = self.session.opens_with(&entry) {
                        column = column.child(row(c.details_opens_with, app));
                    }
                }
            }
            // Plugins' rows (folio's `details`), fetched in the background.
            if let Some(path) = entry.as_local_path() {
                let mime = entry.mime.as_ref().map(|mime| mime.as_str().to_string());
                for (label, value) in self.plugins.details_for(path.as_path(), mime.as_deref()) {
                    column = column.child(row_owned(label, value, p));
                }
            }
            column = column.child(div().h(px(1.0)).bg(p.divider));
        }

        if let Some(placeholder) = self.session.preview.placeholder(c) {
            return column
                .child(fluent::label(placeholder, BODY, p.text_secondary))
                .into_any_element();
        }

        let crate::preview::PreviewSlot::Ready(preview) = self.session.preview.slot() else {
            return column.into_any_element();
        };
        match preview.as_ref() {
            files_preview::Preview::Image(image) => {
                // The picture itself is at the top of the pane.
                column = column.child(fluent::label(
                    crate::preview::dimensions_line(image, c),
                    BODY,
                    p.text_primary,
                ));
            }
            files_preview::Preview::Text(text) => {
                column = column
                    .child(fluent::label(
                        format!(
                            "{}: {} · {}",
                            c.preview_encoding,
                            text.encoding.as_str(),
                            crate::i18n::counted(text.lines, c.line_one, c.line_count)
                        ),
                        CAPTION,
                        p.text_secondary,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .text_size(px(12.0))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(p.text_primary)
                            .overflow_hidden()
                            .child(text.text.clone()),
                    );
                if text.truncated {
                    column = column.child(fluent::label(
                        c.preview_truncated,
                        CAPTION,
                        p.text_secondary,
                    ));
                }
            }
            files_preview::Preview::Folder(summary) => {
                column = column
                    .child(fluent::label(
                        format!(
                            "{} · {}",
                            crate::i18n::counted(
                                summary.files,
                                c.preview_folder_file_one,
                                c.preview_folder_files
                            ),
                            crate::i18n::counted(
                                summary.directories,
                                c.preview_folder_folder_one,
                                c.preview_folder_folders
                            ),
                        ),
                        BODY,
                        p.text_primary,
                    ))
                    .child(fluent::label(
                        // With folder sizes on, the whole folder's total
                        // (or its state); off, what the folder itself holds
                        // directly, under its own name.
                        match self
                            .session
                            .focused_entry()
                            .filter(|entry| entry.kind == files_core::EntryKind::Directory)
                            .filter(|_| self.session.preferences.folder_sizes)
                        {
                            Some(entry) => format!(
                                "{}: {}",
                                c.details_size,
                                self.session.size_label(entry).text
                            ),
                            None => format!(
                                "{}: {}",
                                c.preview_folder_size,
                                crate::format::bytes(summary.immediate_bytes)
                            ),
                        },
                        BODY,
                        p.text_primary,
                    ));
                if summary.truncated {
                    column = column.child(fluent::label(
                        c.preview_folder_truncated,
                        CAPTION,
                        p.text_secondary,
                    ));
                }
            }
            files_preview::Preview::Metadata(_)
                if !matches!(
                    self.session.preview.picture_view(c, inner_width),
                    crate::preview::PictureView::None
                ) => {}
            files_preview::Preview::Metadata(meta) => {
                column = column.child(fluent::label(
                    crate::preview::degrade_message(&meta.reason, c),
                    BODY,
                    p.text_secondary,
                ));
            }
        }
        column.into_any_element()
    }

    /// The application details panel.
    ///
    /// The desktop entry's path is here, under a heading that says what it is.
    /// It is a diagnostic, never the application's identity and never something
    /// a click opens.
    pub(crate) fn application_details(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use better_ui::fluent::{self, BODY, BODY_STRONG, CAPTION, button::Button as KitButton};
        let c = crate::i18n::copy(self.locale());
        let p = fluent::palette(cx);
        let details = self.session.details.clone()?;
        let this = cx.entity().downgrade();
        let line = |text: String| fluent::label(text, CAPTION, p.text_secondary);
        let mut column = v_flex()
            .id("app-details")
            .size_full()
            .flex_shrink_0()
            .h_full()
            .gap(px(8.0))
            .p(px(16.0))
            .overflow_y_scroll()
            .border_l_1()
            // The side slot draws the fill and edge (ticket 141).
            .border_color(gpui::transparent_black())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .child(
                        fluent::label(details.name.clone(), BODY_STRONG, p.text_primary).flex_1(),
                    )
                    .child(
                        KitButton::icon_button("close-details", IconName::Close, c.close).on_click(
                            move |_window, cx| {
                                let _ = this.update(cx, |app, cx| {
                                    app.session.close_details();
                                    cx.notify();
                                });
                            },
                        ),
                    ),
            );
        if let Some(comment) = details.comment.as_ref() {
            column = column.child(fluent::label(comment.clone(), BODY, p.text_primary));
        }
        column = column.child(line(format!(
            "{} · {}",
            crate::i18n::source_kind_label(details.source_kind, c),
            crate::i18n::scope_label_for(details.scope, c)
        )));
        if !details.categories.is_empty() {
            column = column.child(line(format!(
                "{}: {}",
                c.app_details_categories,
                details.categories.join(", ")
            )));
        }
        if !details.mime_types.is_empty() {
            column = column.child(line(format!(
                "{}: {}",
                c.app_details_mime_types,
                details.mime_types.join(", ")
            )));
        }
        column = column.child(line(match &details.executable {
            crate::apps::ExecutableSummary::Resolved(path) => {
                format!("{}: {path}", c.app_details_executable)
            }
            crate::apps::ExecutableSummary::Unresolved(program) => {
                format!("{}: {program}", c.app_details_executable)
            }
            crate::apps::ExecutableSummary::NotApplicable(_) => {
                c.app_details_no_executable.to_string()
            }
        }));
        if details.dbus_activatable {
            column = column.child(line(c.app_details_dbus_activatable.to_string()));
        }
        // How much space it takes and what that counts (ticket 128).
        if let Some(size) = self.session.application_size(&details.desktop_id) {
            let mut text = format!(
                "{}: {}",
                c.details_size,
                crate::app_sizes::size_text(size, c)
            );
            if let Some(note) = crate::app_sizes::size_note(size, c) {
                text = format!("{text} ({note})");
            }
            column = column.child(line(text));
            if let Some(data) = crate::app_sizes::data_text(size, c) {
                column = column.child(line(format!("{data} ({})", c.app_size_data_note)));
            }
        }
        // The diagnostic, labelled as one.
        column = column.child(line(format!(
            "{}: {}",
            c.app_details_source, details.source_path
        )));
        for warning in &details.warnings {
            column = column.child(fluent::label(
                format!("{}: {warning}", c.app_details_warnings),
                CAPTION,
                p.caution,
            ));
        }
        let inner = column.into_any_element();
        Some(self.side_slot(inner, window, cx))
    }

    /// Better App Chooser, embedded.
    pub(crate) fn chooser_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entity = self.chooser.clone()?;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                // It covers the window to its rounded corners (ticket 141).
                .child(better_ui::window_chrome::corner_fill(
                    cx.theme().background.opacity(0.8),
                ))
                .child(
                    div()
                        .w(px(680.0))
                        .max_h(px(560.0))
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .child(entity),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use better_ui::fluent::{
            self, BODY, BODY_STRONG,
            dialog::{ContentDialog, DefaultButton, DialogButtons, DialogResult},
            text_box::TextBox,
        };
        let c = copy(self.locale());
        let dialog = self.session.dialog.clone()?;
        if let PendingDialog::Compress(chooser) = &dialog {
            return Some(self.compress_dialog(chooser, cx));
        }
        let (title, confirm_label) = match &dialog {
            PendingDialog::NewFolder => (c.new_folder_name, c.new_folder),
            PendingDialog::NewFile => (c.new_file_name, c.new_file),
            PendingDialog::Rename(_) => (c.rename_to, c.rename),
            PendingDialog::RenameBookmark(_) => (c.bookmark_label_placeholder, c.rename_bookmark),
            PendingDialog::ConfirmDelete { .. } => (c.confirm_delete_title, c.confirm),
            PendingDialog::Compress(_) => (c.compress_title, c.compress),
            PendingDialog::UnlockDrive { .. } => (c.drive_unlock_title, c.drive_unlock),
            PendingDialog::Format { .. } => (c.format_title, c.format_confirm),
            PendingDialog::WriteImage { .. } => (c.write_image_title, c.write_image_confirm),
        };
        let title: SharedString = match &dialog {
            PendingDialog::Format { device_label, .. } => {
                title.replace("{device}", device_label).into()
            }
            PendingDialog::UnlockDrive { name, .. } => title.replace("{drive}", name).into(),
            PendingDialog::WriteImage {
                device_label,
                image,
                ..
            } => title
                .replace("{device}", device_label)
                .replace("{image}", &image.file_name())
                .into(),
            _ => title.into(),
        };
        let p = fluent::palette(cx);
        let this = cx.entity().downgrade();
        let mut content = ContentDialog::new("files-dialog", title)
            .buttons(DialogButtons {
                primary: Some(confirm_label.into()),
                secondary: None,
                close: Some(c.dismiss.into()),
                default: DefaultButton::Primary,
            })
            .on_result(move |result, window, cx| {
                let _ = this.update(cx, |app, cx| match result {
                    DialogResult::Primary => app.submit_dialog(window, cx),
                    _ => app.dismiss_dialog(window, cx),
                });
            });
        content = match &dialog {
            PendingDialog::ConfirmDelete { targets } => content.child(fluent::label(
                format!("{} ({})", c.confirm_delete_body, targets.len()),
                BODY,
                p.text_primary,
            )),
            PendingDialog::UnlockDrive { .. } => content.child(
                TextBox::password("drive-passphrase", &self.password_input)
                    .header(c.drive_passphrase),
            ),
            PendingDialog::Format { filesystem, .. } => {
                use better_ui::fluent::toggle::{RadioButtons, RadioOption};
                use storage_platform::FilesystemKind;
                let kinds = FilesystemKind::ALL;
                let options = kinds
                    .iter()
                    .map(|kind| {
                        RadioOption::new(match kind {
                            FilesystemKind::Exfat => c.format_exfat,
                            FilesystemKind::Fat32 => c.format_fat32,
                            FilesystemKind::Ext4 => c.format_ext4,
                        })
                    })
                    .collect();
                let selected = kinds.iter().position(|kind| kind == filesystem);
                let this = cx.entity().downgrade();
                let content = match self.session.erase_caution() {
                    Some(caution) => content.child(fluent::label(caution, BODY, p.critical)),
                    None => content,
                };
                content
                    .child(fluent::label(c.format_warning, BODY, p.critical))
                    .child(
                        RadioButtons::new("format-filesystem", options, selected).on_select(
                            move |index, _window, cx| {
                                let _ = this.update(cx, |app, cx| {
                                    app.session.choose_filesystem(kinds[index]);
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .child(TextBox::new("format-name", &self.dialog_input).header(c.format_name))
            }
            PendingDialog::WriteImage {
                device_label,
                volumes,
                ..
            } => {
                let mut content = match self.session.erase_caution() {
                    Some(caution) => content.child(fluent::label(caution, BODY, p.critical)),
                    None => content,
                };
                content = content.child(fluent::label(
                    c.write_image_warning.replace("{device}", device_label),
                    BODY,
                    p.critical,
                ));
                if !volumes.is_empty() {
                    content = content
                        .child(fluent::label(
                            c.write_image_volumes,
                            BODY_STRONG,
                            p.text_primary,
                        ))
                        .children(volumes.iter().map(|volume| {
                            fluent::label(format!("• {volume}"), BODY, p.text_primary)
                        }));
                }
                content
            }
            _ => content.child(TextBox::new("dialog-field", &self.dialog_input)),
        };
        Some(content.into_any_element())
    }

    /// The format chooser for Compress: one button per format, each labelled
    /// with the archive's file name, so the choice shows what will be made.
    /// The one the keyboard is on is the accent button, which is the one
    /// Enter presses; `keys::chooser_key_for` moves it.
    fn compress_dialog(
        &mut self,
        chooser: &crate::commands::CompressChooser,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use better_ui::fluent::{
            button::Button as KitButton,
            dialog::{ContentDialog, DefaultButton, DialogButtons},
        };
        let c = copy(self.locale());
        let focused = chooser.focused();
        let mut formats = v_flex().gap(px(8.0));
        for format in files_operations::ArchiveFormat::ALL {
            let label = chooser
                .request
                .file_name(format)
                .to_string_lossy()
                .into_owned();
            let button_id = SharedString::from(format!("compress-{}", format.extension()));
            let button = if format == focused {
                KitButton::accent(button_id, label)
            } else {
                KitButton::standard(button_id, label)
            };
            let this = cx.entity().downgrade();
            formats = formats.child(button.full_width().on_click(move |_window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.session.compress(format);
                    cx.notify();
                });
            }));
        }
        let this = cx.entity().downgrade();
        ContentDialog::new("compress-dialog", c.compress_title)
            .buttons(DialogButtons {
                primary: None,
                secondary: None,
                close: Some(c.dismiss.into()),
                default: DefaultButton::None,
            })
            .on_result(move |_result, window, cx| {
                let _ = this.update(cx, |app, cx| app.dismiss_dialog(window, cx));
            })
            .child(formats)
            .into_any_element()
    }

    /// The Performance mode confirmation: every risk in words, each one ticked
    /// by hand, and a confirm button that stays disabled until all of them
    /// are. The decisions are `crate::policy`'s; this only draws them.
    pub(crate) fn policy_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use better_ui::fluent::{
            self, BODY,
            button::Button as KitButton,
            toggle::{CheckBox, CheckState},
        };
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let confirmation = self.session.policy_confirmation.clone()?;
        let can_confirm = confirmation.can_confirm();

        let mut risks = v_flex().gap(px(8.0));
        for (key, ticked) in confirmation.risks() {
            let text = crate::policy::risk_text(key, c).unwrap_or(key);
            let this = cx.entity().downgrade();
            risks = risks.child(
                CheckBox::new(
                    SharedString::from(format!("policy-risk-{key}")),
                    if ticked {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                )
                .label(text)
                .on_change(move |_state, _window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        app.session.toggle_policy_risk(key);
                        cx.notify();
                    });
                }),
            );
        }
        let cancel = cx.entity().downgrade();
        let confirm = cancel.clone();
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                // It covers the window to its rounded corners (ticket 141).
                .child(better_ui::window_chrome::corner_fill(p.smoke))
                .child(
                    v_flex()
                        .w(px(460.0))
                        .max_w_full()
                        .gap(px(12.0))
                        .p(px(24.0))
                        .rounded(fluent::radius::MD)
                        .border_1()
                        .border_color(p.stroke)
                        .bg(p.dialog)
                        .child(fluent::label(
                            c.policy_title.replace("{device}", &confirmation.label),
                            fluent::SUBTITLE,
                            p.text_primary,
                        ))
                        .child(fluent::label(c.policy_intro, BODY, p.text_secondary))
                        .child(risks)
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .justify_end()
                                .flex_wrap()
                                .child(
                                    KitButton::standard("policy-cancel", c.policy_cancel).on_click(
                                        move |_window, cx| {
                                            let _ = cancel.update(cx, |app, cx| {
                                                app.session.cancel_policy();
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    KitButton::accent("policy-confirm", c.policy_turn_on)
                                        .disabled(!can_confirm)
                                        .on_click(move |_window, cx| {
                                            let _ = confirm.update(cx, |app, cx| {
                                                app.session.confirm_policy();
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn row_owned(label: String, value: String, p: &better_ui::fluent::Palette) -> Div {
    use better_ui::fluent::{self, BODY, CAPTION};
    v_flex()
        .gap(px(2.0))
        .child(fluent::label(label, CAPTION, p.text_secondary))
        .child(fluent::label(value, BODY, p.text_primary))
}

impl FilesApp {
    /// "This PC" (ticket 122): every drive as a tile with its icon, name,
    /// a bar of how full it is and the free space, as File Explorer draws
    /// them. A click opens the drive, mounting it first when it is not.
    pub(crate) fn drives_tiles(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use better_ui::fluent::{self, BODY_STRONG, CAPTION, SUBTITLE};
        let c = copy(self.locale());
        let p = fluent::palette(cx);
        let drives = self.session.shown_drives();
        let tiles = drives.into_iter().map(|drive| {
            let key = drive.key.clone();
            let this = cx.entity().downgrade();
            let capacity = drive.capacity;
            let warning = capacity.is_some_and(|capacity| capacity.is_nearly_full());
            let hover = p.subtle_fill;
            div()
                .id(SharedString::from(format!("drive-tile-{}", drive.key)))
                .w(px(280.0))
                .min_h(px(84.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .p(px(12.0))
                .rounded(fluent::radius::SM)
                .bg(p.card)
                .border_1()
                .border_color(p.card_stroke)
                .hover(move |style| style.bg(hover))
                .cursor_pointer()
                .child(crate::icons::drive_row_icon(&drive).element(
                    px(32.0),
                    better_ui::icon_set::Placement::Labelled,
                    p,
                    false,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(fluent::label(drive.name(c), BODY_STRONG, p.text_primary).truncate())
                        .children(capacity.map(|capacity| {
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(p.strong_stroke_disabled)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(capacity.used_fraction() as f32))
                                        .bg(if warning { p.caution } else { p.accent }),
                                )
                        }))
                        .children(drive.caption(c).map(|caption| {
                            fluent::label(caption, CAPTION, p.text_secondary).truncate()
                        })),
                )
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        // The page stays while a drive asks for its
                        // passphrase or mounts; going there closes it.
                        if app.session.open_drive(&key) {
                            app.drives_page = None;
                        }
                        app.after_location_change(window);
                        cx.notify();
                    });
                })
        });
        v_flex()
            .id("this-pc")
            .size_full()
            .p(px(24.0))
            .gap(px(16.0))
            .overflow_y_scroll()
            .child(fluent::label(c.this_pc, SUBTITLE, p.text_primary))
            .child(div().flex().flex_wrap().gap(px(12.0)).children(tiles))
            .into_any_element()
    }
}
