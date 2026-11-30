use super::{
    ACCESS_SET_LIST_WIDTH, BODY, BUILDING, CONTROL_HEIGHT, Combobox, ComboboxEffect, ComboboxEvent,
    ComboboxOption, Cx, El, FOLDER, HEADER, Key, Kit, LABEL, PLUS, SMALL, ScrollSpec, TITLE,
    TextInput, button, col, disabled_button, dropdown_trigger, el, icon, icon_button, label, row,
    switch, text,
};
use crate::{
    Command, Sesh,
    theme::Colors,
    workspaces::{Action, Attachment, Description, Kind, Mapping, Review, Trust},
};
use rune_kit::ComboboxState;

pub(super) fn view(s: &Sesh, cx: &Cx<Sesh>, k: &Kit, layers: &mut Vec<El>, c: &Colors) -> El {
    let state = &s.workspaces;
    let editing = state.attachment.is_some() || state.mapping.is_some();
    let can_create = state.folder.as_ref().is_some_and(|folder| {
        state
            .description
            .as_ref()
            .is_none_or(|description| description.root != *folder)
    });
    row()
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .child(folders(s, k, c))
        .child(el().w(1.).h_full().fill(c.border))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .min_h(0.)
                .fill(c.panel.alpha(0.25))
                .role("region")
                .label("Workspace details")
                .child(
                    row()
                        .h(HEADER)
                        .pl(18.)
                        .pr(cx.chrome_insets().trailing.max(12.))
                        .gap(8.)
                        .center_y()
                        .window_drag()
                        .child(
                            label(
                                state
                                    .folder
                                    .as_deref()
                                    .map_or("Workspace details", folder_name),
                                c.text,
                            )
                            .grow(1.)
                            .min_w(0.),
                        )
                        .children((!editing && (can_create || state.folder.is_none())).then(
                            || {
                                icon_button(
                                    "workspace-create-binding",
                                    "Create binding",
                                    &PLUS,
                                    Command::Workspace(Action::Attach { editing: false }),
                                    c,
                                )
                                .disabled(s.workspace_busy() || !can_create)
                            },
                        )),
                )
                .child(details(s, k, layers, c)),
        )
}

fn folders(s: &Sesh, k: &Kit, c: &Colors) -> El {
    let state = &s.workspaces;
    let busy = s.workspace_busy();
    let selected = state
        .description
        .as_ref()
        .map(|description| description.root.as_str())
        .or(state.folder.as_deref());
    let mut list = col()
        .key("workspace-folder-list")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(2.)
        .pb(12.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("list")
        .label("Discovered workspaces");
    if state.roots.is_empty() && state.list_error.is_none() {
        list = list.child(
            text(if state.list_loaded {
                "No workspaces yet."
            } else {
                "Loading workspaces…"
            })
            .font(SMALL)
            .color(c.muted)
            .role("status"),
        );
    }
    for root in &state.roots {
        let path = root.clone();
        let is_selected = selected == Some(root.as_str());
        list = list.child(
            row().role("listitem").child(
                row()
                    .key(format!("folder-{root}"))
                    .role("button")
                    .label(root)
                    .help(root)
                    .h(42.)
                    .w_full()
                    .px(8.)
                    .gap(8.)
                    .center_y()
                    .radius(6.)
                    .fill(if is_selected {
                        c.selection
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .hover(c.text.alpha(0.035))
                    .focus_selected(is_selected)
                    .focusable(!busy)
                    .focus_ring(2., 1., c.accent)
                    .disabled(busy)
                    .child(icon(&FOLDER, 16.).color(c.muted))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(2.)
                            .child(label(
                                folder_name(root),
                                if is_selected { c.selected_text } else { c.text },
                            ))
                            .child(text(root).font(SMALL).color(c.muted).truncate()),
                    )
                    .on_press_tx(move |s: &mut Sesh, tx| {
                        s.dispatch(Command::Workspace(Action::SelectFolder(path.clone())), tx);
                    }),
            ),
        );
    }
    col()
        .w(ACCESS_SET_LIST_WIDTH)
        .min_w(220.)
        .min_h(0.)
        .pt(HEADER + 12.)
        .px(12.)
        .gap(10.)
        .child(
            row()
                .gap(6.)
                .child(
                    TextInput::new(&state.path)
                        .width(None)
                        .text_style(BODY)
                        .height(CONTROL_HEIGHT)
                        .placeholder(if s.wsl_enabled {
                            "Absolute Linux path"
                        } else {
                            "Folder path"
                        })
                        .label("Workspace folder path")
                        .disabled(busy)
                        .on_edit(|s: &mut Sesh| &mut s.workspaces.path)
                        .on_submit(|s: &mut Sesh, tx| {
                            s.dispatch(Command::Workspace(Action::OpenPath), tx);
                        })
                        .build(k)
                        .key("workspace-path")
                        .help("Enter an absolute folder path and press Enter")
                        .grow(1.)
                        .min_w(0.),
                )
                .children((!s.wsl_enabled).then(|| {
                    disabled_button(
                        "workspace-browse",
                        "Browse",
                        Command::Workspace(Action::Browse),
                        busy,
                        c,
                    )
                    .w(86.)
                })),
        )
        .children(state.folder_error.as_ref().map(|error| alert(error, c)))
        .children(state.list_error.as_ref().map(|error| alert(error, c)))
        .child(list)
}

fn folder_name(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

fn details(s: &Sesh, k: &Kit, layers: &mut Vec<El>, c: &Colors) -> El {
    let state = &s.workspaces;
    let busy = s.workspace_busy();
    let mut content = col()
        .key("workspace-details-scroll")
        .grow(1.)
        .min_h(0.)
        .px(18.)
        .pt(12.)
        .pb(18.)
        .gap(12.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let Some(folder) = &state.folder else {
        return content
            .child(text("Select a workspace").font(BODY).color(c.muted))
            .children(state.error.as_ref().map(|error| alert(error, c)));
    };
    let description = state.description.as_ref();
    let editing = state.attachment.is_some() || state.mapping.is_some();
    content = content
        .child(text(folder).font(SMALL).color(c.muted).wrap())
        .children(state.message.as_ref().map(|message| {
            text(message)
                .font(SMALL)
                .color(c.muted)
                .wrap()
                .role("status")
        }))
        .children(state.error.as_ref().map(|error| alert(error, c)));
    if let Some(attachment) = &state.attachment {
        return content.child(attachment_editor(s, attachment, k, layers, c));
    }
    if let Some(description) = description {
        content = content
            .child(
                row()
                    .gap(10.)
                    .center_y()
                    .child(text(&description.name).font(TITLE).color(c.text).wrap())
                    .child(text(description.kind.label()).font(SMALL).color(c.muted)),
            )
            .children((description.root != *folder).then(|| {
                text(format!("Binding root: {}", description.root))
                    .font(SMALL)
                    .color(c.muted)
                    .wrap()
            }))
            .child(
                row()
                    .gap(6.)
                    .child(
                        disabled_button(
                            "workspace-review-button",
                            "Review targets",
                            Command::Workspace(Action::Review),
                            busy || editing,
                            c,
                        )
                        .w(126.)
                        .fill(c.selection),
                    )
                    .child(
                        disabled_button(
                            "workspace-edit-binding",
                            "Edit binding",
                            Command::Workspace(Action::Attach { editing: true }),
                            busy || editing,
                            c,
                        )
                        .w(104.),
                    ),
            );
    } else if state.error.is_none() {
        content = content.child(text("No binding").font(BODY).color(c.muted));
    }
    if let Some(mapping) = &state.mapping {
        content = content.child(mapping_editor(s, mapping, k, layers, c));
    }
    if let Some(review) = &state.review {
        content = content.child(review_details(
            review,
            description.map_or(folder.as_str(), |description| &description.root),
            busy || editing,
            c,
        ));
    }
    if let Some(description) = description {
        if state.review.is_none() && !description.profiles.is_empty() {
            let mut profiles = col().role("list").label("AWS profiles");
            for profile in &description.profiles {
                let scope = profile.region.as_ref().map_or_else(
                    || profile.org.clone(),
                    |region| format!("{} · {region}", profile.org),
                );
                profiles = profiles.child(profile_row(
                    profile.account_name.as_deref(),
                    &profile.account_id,
                    &profile.alias,
                    &[&profile.role_name, &scope],
                    c,
                ));
            }
            content = content
                .child(text("AWS profiles").font(LABEL).color(c.text))
                .child(profiles);
        }
        if description.kind == Kind::Shared && !description.profiles.is_empty() {
            content = content.child(organizations(description, busy || editing, c));
        }
    }
    content
}

fn alert(message: &str, c: &Colors) -> El {
    text(message)
        .font(SMALL)
        .color(c.danger)
        .wrap()
        .role("alert")
}

fn profile_row(name: Option<&str>, id: &str, profile: &str, details: &[&str], c: &Colors) -> El {
    let title = name.unwrap_or(id);
    let subtitle = if title != id {
        format!("{id} · {profile}")
    } else {
        profile.to_owned()
    };
    row()
        .key(format!("workspace-profile-{profile}"))
        .role("listitem")
        .label(format!("{title}, profile {profile}"))
        .h(48.)
        .w_full()
        .px(12.)
        .gap(12.)
        .center_y()
        .radius(6.)
        .hover(c.text.alpha(0.035))
        .child(icon(&BUILDING, 18.).color(c.muted))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(label(title, c.text).help_when_truncated(title))
                .child(
                    text(&subtitle)
                        .font(SMALL.mono())
                        .color(c.muted)
                        .truncate()
                        .help_when_truncated(subtitle),
                ),
        )
        .child(
            col()
                .w_frac(0.45)
                .max_w(230.)
                .min_w(0.)
                .shrink()
                .children(details.iter().map(|detail| {
                    text(*detail)
                        .font(SMALL)
                        .color(c.muted)
                        .truncate()
                        .help_when_truncated(*detail)
                        .align(rune::Align::End)
                })),
        )
}

fn review_details(review: &Review, expected_root: &str, disabled: bool, c: &Colors) -> El {
    let mut profiles = col().role("list").label("AWS targets");
    for target in &review.targets {
        profiles = profiles.child(profile_row(
            target.account_name.as_deref(),
            &target.account_id,
            &target.alias,
            &[
                &format!("{} · AWS {}", target.role_name, target.region),
                &format!("{} · SSO {}", target.session_name, target.sso_region),
                &target.start_url,
            ],
            c,
        ));
    }
    let (key, label, action) = if review.trust == Trust::Trusted {
        ("workspace-assume", "Assume workspace", Action::Assume)
    } else {
        ("workspace-trust", "Trust reviewed targets", Action::Trust)
    };
    col()
        .key("workspace-review")
        .gap(6.)
        .child(
            row()
                .gap(10.)
                .center_y()
                .child(text("AWS targets").font(LABEL).color(c.text))
                .child(
                    text(match review.trust {
                        Trust::Changed => "Targets changed",
                        Trust::Untrusted => "Not trusted",
                        Trust::Trusted => "Trusted",
                    })
                    .font(SMALL)
                    .color(if review.trust == Trust::Trusted {
                        c.success
                    } else {
                        c.muted
                    }),
                ),
        )
        .children((review.root != expected_root).then(|| {
            text(format!("Binding root: {}", review.root))
                .font(SMALL)
                .color(c.muted)
                .wrap()
        }))
        .child(profiles)
        .child(
            row().child(
                disabled_button(key, label, Command::Workspace(action), disabled, c)
                    .w(176.)
                    .fill(c.selection),
            ),
        )
}

fn organizations(description: &Description, disabled: bool, c: &Colors) -> El {
    let mut mappings = col().gap(4.).role("list").label("Organization mappings");
    for org in description.organizations() {
        let identity = description.organizations.get(org);
        let name = identity.map_or_else(
            || org.to_owned(),
            |identity| format!("{} · {}", identity.start_url, identity.sso_region),
        );
        mappings = mappings.child(
            row()
                .role("listitem")
                .gap(8.)
                .center_y()
                .child(
                    text(&name)
                        .font(SMALL)
                        .color(c.muted)
                        .grow(1.)
                        .min_w(0.)
                        .wrap(),
                )
                .child(
                    disabled_button(
                        &format!("workspace-map-{org}"),
                        "Map SSO session",
                        Command::Workspace(Action::Map(org.into())),
                        disabled,
                        c,
                    )
                    .w(148.)
                    .label(format!("Map SSO session for {name}")),
                ),
        );
    }
    col()
        .gap(6.)
        .child(text("Organization mappings").font(LABEL).color(c.text))
        .child(mappings)
}

fn attachment_editor(
    s: &Sesh,
    attachment: &Attachment,
    k: &Kit,
    layers: &mut Vec<El>,
    c: &Colors,
) -> El {
    let busy = s.workspace_busy();
    let name = attachment
        .set_name
        .as_deref()
        .filter(|name| s.access_sets.get(name).is_some());
    let mut options: Vec<_> = s
        .access_sets
        .sets
        .iter()
        .flatten()
        .map(|set| {
            let mut option = ComboboxOption::new(format!("set-{}", set.name), &set.name);
            option.detail = format!("{} profiles", set.profiles.len());
            option
        })
        .collect();
    let mut create = ComboboxOption::new("create", "Create new access set…");
    create.disabled = s.data.sessions.is_empty();
    options.push(create);
    if s.data.sessions.is_empty() {
        options.push(ComboboxOption::new("add-session", "Add SSO session…"));
    }
    let selected = name.map(|name| format!("set-{name}"));
    let picker = Combobox::new(
        "workspace-set-picker",
        &s.workspaces.set_picker,
        &options,
        |s: &mut Sesh| &mut s.workspaces.set_picker,
    )
    .label("Saved access set")
    .search_placeholder("Search access sets")
    .empty_message(
        if s.access_sets.sets.is_none() && s.access_sets.load_error.is_none() {
            "Loading access sets…"
        } else {
            "No matching saved access sets."
        },
    )
    .width(228.)
    .disabled(busy)
    .current(selected.as_deref())
    .trigger(picker_trigger(
        "workspace-set-picker",
        "Saved access set",
        name.zip(selected.as_deref()),
        busy,
        |s| &mut s.workspaces.set_picker,
        k,
        c,
    ))
    .on_choose(|s: &mut Sesh, choice, tx| match choice {
        "create" => s.dispatch(Command::Workspace(Action::CreateSet), tx),
        "add-session" => s.dispatch(Command::NewSession, tx),
        _ => {
            if let Some(name) = choice.strip_prefix("set-") {
                s.dispatch(Command::Workspace(Action::SelectSet(name.into())), tx);
            }
        }
    })
    .build(k, layers);
    let shared = attachment.kind == Kind::Shared;
    let inherited_personal = !attachment.editing
        && attachment.kind == Kind::Shared
        && s.workspaces
            .description
            .as_ref()
            .is_some_and(|description| description.kind == Kind::Personal);
    col()
        .gap(10.)
        .child(
            text(if attachment.editing {
                "Edit binding"
            } else {
                "Create binding"
            })
            .font(TITLE)
            .color(c.text),
        )
        .children(
            (s.workspaces.folder.as_ref() != Some(&attachment.folder))
                .then(|| text(&attachment.folder).font(SMALL).color(c.muted).wrap()),
        )
        .child(
            row().child(
                switch(
                    "workspace-shared",
                    "Shared",
                    shared,
                    Command::Workspace(Action::SelectKind(if shared {
                        Kind::Personal
                    } else {
                        Kind::Shared
                    })),
                    c,
                )
                .disabled(busy)
                .focusable(!busy),
            ),
        )
        .children(inherited_personal.then(|| {
            text("Inherited personal binding takes precedence.")
                .font(SMALL)
                .color(c.muted)
                .wrap()
        }))
        .children(s.access_sets.load_error.as_ref().map(|error| {
            col().gap(6.).child(alert(error, c)).child(
                row().child(
                    button(
                        "workspace-retry-sets",
                        "Retry access sets",
                        Command::Workspace(Action::RetrySets),
                        c,
                    )
                    .w(134.),
                ),
            )
        }))
        .child(picker)
        .child(
            row()
                .gap(6.)
                .child(
                    disabled_button(
                        "workspace-cancel-attachment",
                        "Cancel",
                        Command::Workspace(Action::Cancel),
                        busy,
                        c,
                    )
                    .w(76.),
                )
                .child(
                    disabled_button(
                        "workspace-save-attachment",
                        "Save binding",
                        Command::Workspace(Action::SaveAttachment),
                        busy || name.is_none(),
                        c,
                    )
                    .w(114.)
                    .fill(c.selection),
                ),
        )
}

fn mapping_editor(s: &Sesh, mapping: &Mapping, k: &Kit, layers: &mut Vec<El>, c: &Colors) -> El {
    let busy = s.workspace_busy();
    let name = mapping.session.as_deref();
    let options: Vec<_> = s
        .data
        .sessions
        .iter()
        .map(|session| {
            let mut option = ComboboxOption::new(&session.name, &session.name);
            option.detail = format!("{} · {}", session.start_url, session.sso_region);
            option
        })
        .collect();
    let organization = s
        .workspaces
        .description
        .as_ref()
        .and_then(|description| description.organizations.get(&mapping.org));
    let identity = organization.map_or_else(
        || mapping.org.clone(),
        |identity| format!("{} · {}", identity.start_url, identity.sso_region),
    );
    let picker = Combobox::new(
        "workspace-session-picker",
        &s.workspaces.session_picker,
        &options,
        |s: &mut Sesh| &mut s.workspaces.session_picker,
    )
    .label("Local SSO session")
    .search_placeholder("Search SSO sessions")
    .empty_message("No matching SSO sessions.")
    .width(228.)
    .disabled(busy)
    .current(name)
    .trigger(picker_trigger(
        "workspace-session-picker",
        "Local SSO session",
        name.map(|name| (name, name)),
        busy,
        |s| &mut s.workspaces.session_picker,
        k,
        c,
    ))
    .on_choose(|s: &mut Sesh, name, tx| {
        s.dispatch(Command::Workspace(Action::SelectSession(name.into())), tx);
    })
    .build(k, layers);
    col()
        .gap(8.)
        .child(text("Map organization").font(LABEL).color(c.text))
        .child(text(identity).font(BODY).color(c.muted).wrap())
        .child(picker)
        .children(options.is_empty().then(|| {
            row().child(
                button(
                    "workspace-map-add-session",
                    "Add SSO session",
                    Command::NewSession,
                    c,
                )
                .w(136.),
            )
        }))
        .child(
            row()
                .gap(6.)
                .child(
                    disabled_button(
                        "workspace-cancel-mapping",
                        "Cancel",
                        Command::Workspace(Action::Cancel),
                        busy,
                        c,
                    )
                    .w(76.),
                )
                .child(
                    disabled_button(
                        "workspace-save-mapping",
                        "Save mapping",
                        Command::Workspace(Action::SaveMapping),
                        busy || name.is_none(),
                        c,
                    )
                    .w(122.)
                    .fill(c.selection),
                ),
        )
}

fn picker_trigger(
    key: &'static str,
    title: &str,
    selected: Option<(&str, &str)>,
    disabled: bool,
    access: fn(&mut Sesh) -> &mut ComboboxState,
    k: &Kit,
    c: &Colors,
) -> El {
    let value = selected.map_or(title, |(label, _)| label);
    let current = selected.map(|(_, id)| id.to_owned());
    dropdown_trigger(value, None, true, selected.is_none(), k, c)
        .key(key)
        .w_full()
        .role("combobox")
        .label(title)
        .a11y_value(value)
        .focusable(!disabled)
        .disabled(disabled)
        .focus_ring(2., 1., c.accent)
        .hover(c.control_hover)
        .on_key(move |s: &mut Sesh, event, tx| {
            if disabled
                || event.key != Key::Enter
                || event.mods.cmd
                || event.mods.alt
                || event.mods.ctrl
            {
                return false;
            }
            if !tx.key_repeat() {
                for ComboboxEffect::Reveal(id) in access(s).step(ComboboxEvent::Toggle {
                    current: current.as_deref(),
                }) {
                    tx.scroll_into_view(format!("{key}-option-{id}"));
                }
            }
            true
        })
}
