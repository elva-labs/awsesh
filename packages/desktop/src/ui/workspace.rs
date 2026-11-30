use super::{
    ACCESS_SET_LIST_WIDTH, BODY, CONTROL_HEIGHT, Combobox, ComboboxEffect, ComboboxEvent,
    ComboboxOption, Cx, El, FOLDER, HEADER, Key, Kit, LABEL, SMALL, ScrollSpec, TITLE, TextInput,
    button, col, disabled_button, dropdown_trigger, el, icon, label, row, sidebar_item, text,
};
use crate::{
    Command, Sesh,
    theme::Colors,
    workspaces::{Action, Attachment, Description, Kind, Mapping, Review, Trust},
};
use rune_kit::ComboboxState;

pub(super) fn view(s: &Sesh, cx: &Cx<Sesh>, k: &Kit, layers: &mut Vec<El>, c: &Colors) -> El {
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
                        .pr(cx.chrome_insets().trailing)
                        .window_drag(),
                )
                .child(details(s, k, layers, c)),
        )
}

fn folders(s: &Sesh, k: &Kit, c: &Colors) -> El {
    let state = &s.workspaces;
    let busy = s.workspace_busy();
    let path_empty = state.path.text.is_empty();
    let mut list = col()
        .key("workspace-folder-list")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(4.)
        .pb(12.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("list")
        .label("Subfolders");
    if let Some(listing) = &state.listing {
        list = list.child(text(&listing.folder).font(SMALL).color(c.muted).wrap());
        if listing.folders.is_empty() {
            list = list.child(text("No visible subfolders").font(SMALL).color(c.muted));
        }
        for folder in &listing.folders {
            let path = folder.path.clone();
            let selected = state.folder.as_deref() == Some(path.as_str());
            list = list.child(
                sidebar_item(format!("folder-{path}"), &folder.name, selected, c)
                    .focus_ring(2., 1., c.accent)
                    .disabled(busy)
                    .child(icon(&FOLDER, 16.).color(c.muted))
                    .child(label(&folder.name, c.text).grow(1.).min_w(0.))
                    .on_press_tx(move |s: &mut Sesh, tx| {
                        s.dispatch(Command::Workspace(Action::Browse(Some(path.clone()))), tx);
                    }),
            );
        }
    }
    col()
        .w(ACCESS_SET_LIST_WIDTH)
        .min_w(220.)
        .min_h(0.)
        .pt(HEADER + 12.)
        .px(12.)
        .gap(10.)
        .child(text("Workspace folder").font(LABEL).color(c.text))
        .child(if s.wsl_enabled {
            text("Browse the default WSL distribution or enter a Linux path such as /home/name/project.")
                .font(SMALL)
                .color(c.muted)
                .wrap()
        } else {
            text("Browse to a folder or enter its full path.")
                .font(SMALL)
                .color(c.muted)
                .wrap()
        })
        .child(
            TextInput::new(&state.path)
                .width(None)
                .text_style(BODY)
                .height(CONTROL_HEIGHT)
                .placeholder("Absolute folder path")
                .label("Workspace folder path")
                .disabled(busy)
                .on_edit(|s: &mut Sesh| &mut s.workspaces.path)
                .on_submit(|s: &mut Sesh, tx| {
                    s.dispatch(Command::Workspace(Action::SelectFolder), tx);
                })
                .build(k)
                .key("workspace-path"),
        )
        .child(
            row()
                .gap(6.)
                .child(
                    disabled_button(
                        "workspace-browse-path",
                        "Browse",
                        Command::Workspace(Action::BrowsePath),
                        busy || path_empty,
                        c,
                    )
                    .w(76.),
                )
                .child(
                    disabled_button(
                        "workspace-select-folder",
                        "Use folder",
                        Command::Workspace(Action::SelectFolder),
                        busy || path_empty,
                        c,
                    )
                    .w(98.)
                    .fill(c.selection),
                ),
        )
        .children(state.folder_error.as_ref().map(|error| alert(error, c)))
        .child(
            row()
                .gap(6.)
                .child(
                    disabled_button(
                        "workspace-home",
                        "Home",
                        Command::Workspace(Action::Browse(None)),
                        busy,
                        c,
                    )
                    .w(76.),
                )
                .children(state.listing.as_ref().and_then(|listing| {
                    listing.parent.as_ref().map(|parent| {
                        disabled_button(
                            "workspace-parent",
                            "Parent folder",
                            Command::Workspace(Action::Browse(Some(parent.clone()))),
                            busy,
                            c,
                        )
                        .w(118.)
                    })
                })),
        )
        .child(list)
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
            .child(text("Choose a workspace folder").font(TITLE).color(c.text))
            .child(
                text("Select a project folder to find its suggested AWS profiles or attach an access set.")
                    .font(BODY)
                    .color(c.muted)
                    .wrap(),
            )
            .children(state.error.as_ref().map(|error| alert(error, c)))
            .children(busy.then(|| text("Loading…").font(SMALL).color(c.muted).role("status")));
    };
    let description = state.description.as_ref();
    let editing = state.attachment.is_some() || state.mapping.is_some();
    content = content
        .child(text("Selected folder").font(LABEL).color(c.text))
        .child(text(folder).font(BODY).color(c.muted).wrap())
        .children(state.message.as_ref().map(|message| {
            text(message)
                .font(SMALL)
                .color(c.muted)
                .wrap()
                .role("status")
        }))
        .children(busy.then(|| text("Working…").font(SMALL).color(c.muted).role("status")))
        .children(state.error.as_ref().map(|error| alert(error, c)));
    if let Some(description) = description {
        content = content
            .child(text(&description.name).font(TITLE).color(c.text).wrap())
            .child(
                text(match description.kind {
                    Kind::Personal => "Personal binding · local configuration",
                    Kind::Shared => "Shared binding · .sesh/workspace.json",
                })
                .font(BODY)
                .color(c.muted)
                .wrap(),
            )
            .child(
                text(format!("Binding root: {}", description.root))
                    .font(SMALL)
                    .color(c.muted)
                    .wrap(),
            )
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
        if description.root != *folder && !editing {
            content = content.child(
                row().child(
                    disabled_button(
                        "workspace-create-here",
                        "Create binding here",
                        Command::Workspace(Action::Attach { editing: false }),
                        busy,
                        c,
                    )
                    .w(156.),
                ),
            );
        }
    } else if !editing {
        content = content
            .children(state.error.is_none().then(|| {
                text("No workspace binding found")
                    .font(TITLE)
                    .color(c.text)
                    .wrap()
            }))
            .child(
                row().child(
                    disabled_button(
                        "workspace-create-binding",
                        "Create binding",
                        Command::Workspace(Action::Attach { editing: false }),
                        busy,
                        c,
                    )
                    .w(136.)
                    .fill(c.selection),
                ),
            );
    }
    if let Some(attachment) = &state.attachment {
        return content.child(attachment_editor(s, attachment, k, layers, c));
    }
    if let Some(mapping) = &state.mapping {
        content = content.child(mapping_editor(s, mapping, k, layers, c));
    }
    if let Some(review) = &state.review {
        content = content.child(review_details(review, busy || editing, c));
    }
    if let Some(description) = description {
        if description.kind == Kind::Shared {
            content = content.child(organizations(description, busy || editing, c));
        }
        if state.review.is_none() {
            content = content.child(text("Suggested AWS profiles").font(LABEL).color(c.text));
            for profile in &description.profiles {
                let organization = description.organizations.get(&profile.org);
                let mut identity = format!("{} · {}", profile.account_id, profile.role_name);
                if let Some(region) = &profile.region {
                    identity.push_str(&format!(" · {region}"));
                }
                content = content.child(profile_card(
                    &profile.alias,
                    &identity,
                    organization
                        .map_or(profile.org.as_str(), |identity| identity.start_url.as_str()),
                    c,
                ));
            }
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

fn profile_card(alias: &str, identity: &str, organization: &str, c: &Colors) -> El {
    col()
        .gap(3.)
        .padding(10.)
        .radius(6.)
        .fill(c.element)
        .child(text(alias).font(LABEL).color(c.text).wrap())
        .child(text(identity).font(BODY).color(c.muted).wrap())
        .child(text(organization).font(SMALL).color(c.muted).wrap())
}

fn review_details(review: &Review, disabled: bool, c: &Colors) -> El {
    let mut profiles = col()
        .key("workspace-review")
        .gap(8.)
        .child(text("Review AWS targets").font(LABEL).color(c.text))
        .child(text(&review.root).font(SMALL).color(c.muted).wrap())
        .child(
            text(match review.trust {
                Trust::Changed => {
                    "Targets changed. Review them and trust this revision to continue."
                }
                Trust::Untrusted => "Review and trust these targets before assuming.",
                Trust::Trusted => {
                    "Trusted · Assuming writes persistent profiles to your AWS credentials file."
                }
            })
            .font(BODY)
            .color(c.muted)
            .wrap(),
        );
    for target in &review.targets {
        profiles = profiles.child(profile_card(
            &target.alias,
            &format!("{} · {}", target.account_id, target.role_name),
            &format!(
                "{} · {} ({}) · AWS region {}",
                target.session_name, target.start_url, target.sso_region, target.region,
            ),
            c,
        ));
    }
    let (key, label, action) = if review.trust == Trust::Trusted {
        ("workspace-assume", "Assume workspace", Action::Assume)
    } else {
        ("workspace-trust", "Trust reviewed targets", Action::Trust)
    };
    profiles.child(
        row().child(
            disabled_button(key, label, Command::Workspace(action), disabled, c)
                .w(176.)
                .fill(c.selection),
        ),
    )
}

fn organizations(description: &Description, disabled: bool, c: &Colors) -> El {
    let mut section = col()
        .gap(6.)
        .child(text("Organization mappings").font(LABEL).color(c.text));
    for org in description.organizations() {
        let identity = description.organizations.get(org);
        let name = identity.map_or_else(
            || org.to_owned(),
            |identity| format!("{} · {}", identity.start_url, identity.sso_region),
        );
        section = section.child(
            col()
                .gap(4.)
                .child(text(&name).font(SMALL).color(c.muted).wrap())
                .child(
                    row().child(
                        disabled_button(
                            &format!("workspace-map-{org}"),
                            "Map SSO session",
                            Command::Workspace(Action::Map(org.into())),
                            disabled,
                            c,
                        )
                        .w(130.)
                        .label(format!("Map SSO session for {name}")),
                    ),
                ),
        );
    }
    section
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
    let options: Vec<_> = s
        .access_sets
        .sets
        .iter()
        .flatten()
        .map(|set| {
            let mut option = ComboboxOption::new(&set.name, &set.name);
            option.detail = format!("{} AWS profiles", set.profiles.len());
            option
        })
        .collect();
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
    .current(name)
    .trigger(picker_trigger(
        "workspace-set-picker",
        "Saved access set",
        name,
        busy,
        |s| &mut s.workspaces.set_picker,
        k,
        c,
    ))
    .on_choose(|s: &mut Sesh, name, tx| {
        s.dispatch(Command::Workspace(Action::SelectSet(name.into())), tx);
    })
    .build(k, layers);
    let mut kinds = row().gap(6.);
    for kind in [Kind::Personal, Kind::Shared] {
        let selected = attachment.kind == kind;
        kinds = kinds.child(
            disabled_button(
                &format!("workspace-kind-{}", kind.label().to_ascii_lowercase()),
                kind.label(),
                Command::Workspace(Action::SelectKind(kind)),
                busy,
                c,
            )
            .w(90.)
            .focus_selected(selected)
            .fill(if selected { c.selection } else { c.element }),
        );
    }
    let (create_label, create_command) = if s.data.sessions.is_empty() {
        ("Add SSO session", Command::NewSession)
    } else {
        ("Create access set…", Command::Workspace(Action::CreateSet))
    };
    let scope = match attachment.kind {
        Kind::Personal => {
            "Link to a saved access set in your local configuration. A shared declaration, if present, stays in the folder."
        }
        Kind::Shared => {
            "Write a portable snapshot to .sesh/workspace.json. Review it before assuming."
        }
    };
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
        .child(text(&attachment.folder).font(BODY).color(c.muted).wrap())
        .child(kinds)
        .child(text(scope).font(SMALL).color(c.muted).wrap())
        .children(inherited_personal.then(|| {
            text("The inherited personal binding takes precedence on this machine.")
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
            row().child(
                disabled_button(
                    "workspace-create-set",
                    create_label,
                    create_command,
                    busy,
                    c,
                )
                .w(152.),
            ),
        )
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
        name,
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
        .child(text("Choose the matching local SSO session. This mapping applies to all shared workspaces that use this organization.")
            .font(SMALL).color(c.muted).wrap())
        .child(picker)
        .children(options.is_empty().then(|| row().child(button("workspace-map-add-session", "Add SSO session", Command::NewSession, c).w(136.))))
        .child(
            row()
                .gap(6.)
                .child(disabled_button("workspace-cancel-mapping", "Cancel", Command::Workspace(Action::Cancel), busy, c).w(76.))
                .child(disabled_button("workspace-save-mapping", "Save mapping", Command::Workspace(Action::SaveMapping), busy || name.is_none(), c)
                    .w(122.)
                    .fill(c.selection)),
        )
}

fn picker_trigger(
    key: &'static str,
    title: &str,
    selected: Option<&str>,
    disabled: bool,
    access: fn(&mut Sesh) -> &mut ComboboxState,
    k: &Kit,
    c: &Colors,
) -> El {
    let value = selected.unwrap_or(title);
    let current = selected.map(str::to_owned);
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
