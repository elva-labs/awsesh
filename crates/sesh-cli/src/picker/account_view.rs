use super::{Picker, RoleIntent, Screen, actions, chrome, dialog};
use crate::snapshot::display;
use chrono::{DateTime, Utc};
use icu_normalizer::DecomposingNormalizerBorrowed;
use opentui::{
    input::{KeyCode, KeyEvent, KeyEventKind, Modifiers},
    prelude::*,
};
use sesh_command_service::display_collation;
use sesh_core::snapshot::Account;
use sesh_workflow::Snapshot;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub(super) const FAVORITES_GROUP: &str = "\0favorites";
const SEARCH_RESULT_LIMIT: usize = 10;

pub(super) fn initial_account(snapshot: &Snapshot, favorites_collapsed: bool) -> Option<String> {
    let grouped = has_groups(&snapshot.accounts);
    let visible_accounts = snapshot.accounts.iter().filter(|account| {
        !grouped || !Group::account(account).collapsed(snapshot, favorites_collapsed)
    });
    visible_accounts
        .clone()
        .find(|account| snapshot.last_account.as_deref() == Some(account.account_id.as_str()))
        .or_else(|| {
            visible_accounts
                .min_by(|left, right| display_collation().compare(&left.name, &right.name))
        })
        .map(|account| account.account_id.clone())
}

pub(super) fn render(picker: &mut Picker, preferred: Option<&str>) {
    let input = picker.input.value();
    let mut query = String::new();
    normalize_search(&input, &mut query);
    let query_changed = picker.filtering && input != picker.account_query;
    if picker.filtering {
        picker.account_query = input;
    }
    let rows = rows(picker, &query);
    let preferred = preferred.filter(|_| !query_changed);
    let selected = preferred
        .and_then(|id| rows.iter().find(|row| row.id == id))
        .or_else(|| {
            preferred
                .filter(|_| preferred == picker.highlighted())
                .and_then(|_| rows.get(picker.list.selected().min(rows.len().saturating_sub(1))))
        })
        .or_else(|| {
            if query.is_empty() {
                None
            } else {
                rows.iter().find(|row| !row.id.starts_with("group:"))
            }
        })
        .or_else(|| rows.first());
    let select = if selected.is_some_and(|row| row.id.starts_with("group:")) {
        "Toggle"
    } else {
        "Select"
    };
    let selected = selected.map(|row| row.id.clone());
    chrome::render(
        picker,
        selected.as_deref(),
        chrome::Page {
            title: format!(
                "Accounts - {}",
                display(picker.snapshot.session.as_deref().unwrap_or_default())
            ),
            subtitle: format!("{} accounts", picker.snapshot.accounts.len()),
            right_header: String::new(),
            placeholder: "Search accounts, roles or groups…",
            empty: "No accounts found".into(),
            rows,
            hints: vec![
                ("select", select),
                ("role_list", "Roles"),
                ("account_favorite", "Favorite"),
                ("account_group", "Group"),
                ("browser_open", "Open in Browser"),
            ],
        },
    );
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Group<'a> {
    Favorites,
    Named(&'a str),
    Other,
}

impl<'a> Group<'a> {
    fn account(account: &'a Account) -> Self {
        if account.pinned {
            Self::Favorites
        } else if let Some(name) = account.group.as_deref().filter(|name| !name.is_empty()) {
            Self::Named(name)
        } else {
            Self::Other
        }
    }

    fn name(self) -> &'a str {
        match self {
            Self::Favorites => FAVORITES_GROUP,
            Self::Named(name) => name,
            Self::Other => "",
        }
    }

    fn title(self) -> String {
        match self {
            Self::Favorites => "★ Favorites".into(),
            Self::Named(name) => display(name),
            Self::Other => "Other accounts".into(),
        }
    }

    fn collapsed(self, snapshot: &Snapshot, favorites_collapsed: bool) -> bool {
        match self {
            Self::Favorites => favorites_collapsed,
            _ => snapshot
                .collapsed_groups
                .iter()
                .any(|name| name == self.name()),
        }
    }
}

fn has_groups(accounts: &[Account]) -> bool {
    accounts
        .iter()
        .any(|account| Group::account(account) != Group::Other)
}

fn favorite_group(account: &Account) -> Option<&str> {
    account
        .group
        .as_deref()
        .filter(|group| account.pinned && !group.is_empty())
}

pub(super) fn account_order(snapshot: &Snapshot) -> Vec<usize> {
    let mut order: Vec<_> = (0..snapshot.accounts.len()).collect();
    if order.len() < 2 {
        return order;
    }
    let collation = display_collation();
    order.sort_by(|&left, &right| {
        let left = &snapshot.accounts[left];
        let right = &snapshot.accounts[right];
        let groups = match (Group::account(left), Group::account(right)) {
            (Group::Named(left), Group::Named(right)) if left != right => {
                collation.compare(left, right)
            }
            (left, right) => left.cmp(&right),
        };
        groups.then_with(|| collation.compare(&left.name, &right.name))
    });
    order
}

fn rank_matches<T>(matches: &mut Vec<T>, score: impl Fn(&T) -> f64 + Copy) {
    // Fuzzysort keeps the best matches in a bounded min-heap, then drains it
    // back-to-front. Equal scores retain the same heap insertion and ordering rules.
    let limit = matches.len().min(SEARCH_RESULT_LIMIT);
    for index in 1..limit {
        sift_match_up(matches, index, score);
    }
    for index in limit..matches.len() {
        if score(&matches[index]) > score(&matches[0]) {
            matches.swap(0, index);
            sift_match_down(&mut matches[..limit], score);
        }
    }
    matches.truncate(limit);
    for end in (1..matches.len()).rev() {
        matches.swap(0, end);
        sift_match_down(&mut matches[..end], score);
    }
}

fn sift_match_down<T>(matches: &mut [T], score: impl Fn(&T) -> f64 + Copy) {
    let mut index = 0;
    let mut left = 1;
    while left < matches.len() {
        let right = left + 1;
        let child = if right < matches.len() && score(&matches[right]) < score(&matches[left]) {
            right
        } else {
            left
        };
        matches.swap(index, child);
        index = child;
        left = 2 * index + 1;
    }
    sift_match_up(matches, index, score);
}

fn sift_match_up<T>(matches: &mut [T], mut index: usize, score: impl Fn(&T) -> f64) {
    while index > 0 {
        let parent = (index - 1) / 2;
        if score(&matches[index]) >= score(&matches[parent]) {
            break;
        }
        matches.swap(index, parent);
        index = parent;
    }
}

fn rows(picker: &Picker, query: &str) -> Vec<chrome::Row> {
    let accounts = &picker.snapshot.accounts;
    let grouped = has_groups(accounts);
    let mut entries = Vec::new();
    let mut normalized = String::new();
    for &index in &picker.account_order {
        let account = &accounts[index];
        let group = Group::account(account);
        let role =
            Picker::preferred_role(account).or_else(|| account.roles.first().map(String::as_str));
        let profile = role
            .and_then(|role| account.profiles.get(role))
            .map(String::as_str)
            .filter(|profile| !profile.is_empty());
        let subtitle = account_subtitle(account, role, profile);
        let mut score = 0.0;
        if !query.is_empty() {
            let category = grouped.then(|| group.title());
            let Some(relevance) = search_score(
                [
                    Some(account.name.as_str()),
                    category.as_deref(),
                    favorite_group(account),
                    Some(&subtitle),
                ],
                query,
                &mut normalized,
            ) else {
                continue;
            };
            score = relevance;
        }
        entries.push((group, account, subtitle, score));
    }
    if !query.is_empty() {
        rank_matches(&mut entries, |entry| entry.3);
    }

    // Keep each category together, at the position of its highest-ranked match.
    let mut positions = BTreeMap::new();
    let mut groups: Vec<(_, Vec<_>)> = Vec::new();
    for (group, account, subtitle, _) in entries {
        let index = *positions.entry(group).or_insert_with(|| {
            let index = groups.len();
            groups.push((group, Vec::new()));
            index
        });
        groups[index].1.push((account, subtitle));
    }

    let mut rows = Vec::new();
    let now = Utc::now();
    for (group, matches) in groups {
        let collapsed = grouped
            && query.is_empty()
            && group.collapsed(&picker.snapshot, picker.favorites_collapsed);
        if grouped {
            let marker = if collapsed { "▸" } else { "▾" };
            rows.push(chrome::Row {
                id: format!("group:{}", group.name()),
                title: format!("{marker} {}", group.title()),
                subtitle: None,
                right: Some(matches.len().to_string()),
                indicator: None,
                tone: if group == Group::Favorites {
                    chrome::Tone::FavoriteCategory
                } else {
                    chrome::Tone::Category
                },
                separator: false,
            });
        }
        if !collapsed {
            for (account, subtitle) in matches {
                rows.push(account_row(
                    picker,
                    account,
                    subtitle,
                    now,
                    !rows.is_empty(),
                ));
            }
        }
    }
    rows
}

pub(super) fn normalize_search(text: &str, normalized: &mut String) {
    let fold_ascii = |character: char| match character {
        '\t'..='\r' | ' ' => None,
        '\\' => Some('/'),
        '"' | '`' => Some('\''),
        character => Some(character.to_ascii_lowercase()),
    };
    normalized.clear();
    normalized.reserve(text.len());
    if text.is_ascii() {
        for byte in text.bytes() {
            if let Some(folded) = fold_ascii(char::from(byte)) {
                normalized.push(folded);
            }
        }
        return;
    }
    let lowercased;
    let text = if text.contains('Σ') {
        lowercased = text.to_lowercase();
        lowercased.as_str()
    } else {
        text
    };
    let normalizer = DecomposingNormalizerBorrowed::new_nfkd();
    // Keep Fuzzysort's one-character substitutions so match offsets and ties stay stable.
    for character in text.chars() {
        if character.is_ascii() {
            if let Some(folded) = fold_ascii(character) {
                normalized.push(folded);
            }
            continue;
        }
        for character in character.to_lowercase() {
            let folded = match character {
                '\u{feff}' => continue,
                character if character.is_whitespace() && character != '\u{85}' => continue,
                '⁄' | '∕' => '/',
                '‘' | '’' | '‚' | '‛' | '“' | '”' | '„' | '‟' | '«' | '»' | '‹' | '›' => {
                    '\''
                }
                '‐' | '–' | '—' | '−' => '-',
                '…' => '.',
                'ø' => 'o',
                'ł' => 'l',
                'đ' | 'ð' => 'd',
                'ı' => 'i',
                'ħ' => 'h',
                'ŧ' => 't',
                '·' => '·',
                character if character.is_ascii() || character.len_utf16() != 1 => character,
                character => {
                    let mut decomposed = normalizer
                        .normalize_iter(std::iter::once(character))
                        .filter(|part| !matches!(part, '\u{300}'..='\u{36f}'));
                    match (decomposed.next(), decomposed.next()) {
                        (Some(part), None) if part.len_utf16() == 1 => part,
                        _ => character,
                    }
                }
            };
            normalized.push(folded);
        }
    }
}

fn search_score(fields: [Option<&str>; 4], query: &str, normalized: &mut String) -> Option<f64> {
    let mut best = f64::NEG_INFINITY;
    for field in fields.into_iter().flatten() {
        normalize_search(field, normalized);
        if let Some(score) = field_score(normalized, query) {
            if score > -1000.0 {
                best = best.max((best + score) / 4.0);
            }
            best = best.max(score);
        }
    }
    // Solid's fuzzy search uses a normalized relevance threshold of 0.5.
    (best >= -1000.075).then_some(best)
}

fn field_score(target: &str, query: &str) -> Option<f64> {
    let word_start = |index: usize| {
        let bytes = target.as_bytes();
        index == 0
            || !bytes[index - 1].is_ascii_alphanumeric()
            || !bytes[index].is_ascii_alphanumeric()
    };
    if !target.as_bytes().contains(query.as_bytes().first()?) {
        return None;
    }
    let first_occurrence = target.find(query);
    let boundary_occurrence = first_occurrence.and_then(|start| {
        target[start..]
            .match_indices(query)
            .map(|(index, _)| index + start)
            .find(|&index| word_start(index))
    });
    let target_length = target.chars().count();
    let query_length = query.chars().count();
    let length_penalty = target_length.checked_sub(query_length)? as f64;
    if let Some(index) = boundary_occurrence.or(first_occurrence) {
        let offset = target[..index].chars().count() as f64;
        let strict = boundary_occurrence.is_some();
        let mut score = -0.2 * offset * offset * if strict { 1.0 } else { 1000.0 };
        if query_length > 1 {
            let bonus = 1.0 + (query_length as f64).powi(2);
            score = (score - length_penalty / 2.0) / bonus;
            if strict {
                score /= bonus;
            }
            score -= length_penalty / 2.0;
            let end = index + query.len();
            if end == target.len() || word_start(end) {
                score += 4.0_f64.min(-score / 2.0);
            }
            return Some(score);
        }
        return Some(score - length_penalty);
    }

    // A non-contiguous match needs a word boundary between its runs.
    if target.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let mut remaining = query.chars();
    let mut next = remaining.next()?;
    let mut first = None;
    let mut previous = None;
    let mut gaps = 0;
    let mut penalty = 0;
    for (position, (index, character)) in target.char_indices().enumerate() {
        let consecutive = previous == position.checked_sub(1) && previous.is_some();
        if character != next || !(consecutive || word_start(index)) {
            continue;
        }
        let start = *first.get_or_insert(position);
        if !consecutive && previous.is_some() {
            gaps += 1;
            penalty += position;
        }
        if let Some(character) = remaining.next() {
            previous = Some(position);
            next = character;
        } else {
            let distance = position - start + 1 - query_length;
            let cost = penalty + (12 + distance) * gaps;
            return Some(-(cost as f64) - 0.2 * (start as f64).powi(2) - length_penalty);
        }
    }
    None
}

fn account_subtitle(account: &Account, role: Option<&str>, profile: Option<&str>) -> String {
    let mut subtitle = format!(
        "{} · {} · {}",
        display(&account.account_id),
        display(role.unwrap_or(if account.roles_loaded {
            "No roles"
        } else {
            "Roles not loaded"
        })),
        display(&account.region),
    );
    if let Some(profile) = profile {
        subtitle.push_str(" · ");
        subtitle.push_str(&display(profile));
    }
    subtitle
}

fn account_row(
    picker: &Picker,
    account: &Account,
    subtitle: String,
    now: DateTime<Utc>,
    separator: bool,
) -> chrome::Row {
    let theme = picker.app.theme();
    let credential = picker
        .snapshot
        .credentials
        .iter()
        .filter(|credential| {
            credential.account_id == account.account_id
                && picker.snapshot.session.as_deref() == Some(&credential.session_name)
        })
        .filter_map(|credential| {
            DateTime::parse_from_rfc3339(&credential.expiration)
                .ok()
                .map(|expiration| (credential.is_default, expiration.to_utc()))
        });
    let mut active_default = false;
    let mut latest = None;
    for (is_default, expiration) in credential {
        active_default |= is_default && expiration > now;
        latest = Some(latest.map_or(expiration, |previous: DateTime<Utc>| {
            previous.max(expiration)
        }));
    }
    let indicator = match latest {
        Some(expiration) if expiration > now => {
            if active_default {
                theme.success
            } else {
                picker.secondary
            }
        }
        _ => theme.error,
    };
    let account_name = display(&account.name);
    let title: String = if account_name.chars().count() > 62 {
        account_name.chars().take(61).chain(['…']).collect()
    } else {
        account_name
    };
    chrome::Row {
        id: account.account_id.clone(),
        title,
        subtitle: Some(subtitle),
        right: latest.map(|expiration| {
            if expiration > now {
                format!("Expires {}", picker.time_format.format(expiration))
            } else {
                "Expired".into()
            }
        }),
        indicator: Some(indicator),
        tone: favorite_group(account).map_or(chrome::Tone::Normal, |group| {
            chrome::Tone::Description(display(group))
        }),
        separator,
    }
}

pub(super) fn render_roles(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::Roles { account_id, intent } = &picker.screen else {
        return;
    };
    let title = match intent {
        RoleIntent::Prefer | RoleIntent::Activate => "Select Role",
        RoleIntent::Console => "Select Role for AWS Console",
    };
    let query = picker.dialog.input.value();
    let mut normalized = String::new();
    let mut needle = String::new();
    normalize_search(&query, &mut needle);
    let mut matched: Vec<_> = picker
        .account(account_id)
        .into_iter()
        .flat_map(|account| &account.roles)
        .filter_map(|role| {
            if needle.is_empty() {
                Some((role, 0.0))
            } else {
                search_score([Some(role), None, None, None], &needle, &mut normalized)
                    .map(|score| (role, score))
            }
        })
        .collect();
    if !needle.is_empty() {
        rank_matches(&mut matched, |entry| entry.1);
    }
    let rows: Vec<_> = matched
        .into_iter()
        .map(|(role, _)| dialog::Row::new(role, display(role)))
        .collect();
    let selected = preferred
        .and_then(|role| rows.iter().position(|row| row.id == role))
        .unwrap_or(0);
    picker.dialog.select(selected);
    picker
        .dialog
        .list_roles(app, title, &picker.keybindings.hint("back"), &rows);
}

pub(super) fn role_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: &KeyEvent) -> bool {
    let mut picker = state.borrow_mut();
    let back = picker.keybindings.matches("back", key);
    let select = picker.keybindings.matches("select", key);
    let shortcuts = Modifiers::CTRL | Modifiers::ALT | Modifiers::META;
    let typing = picker.dialog.editing()
        && matches!(key.code, KeyCode::Char(_))
        && key.modifiers.bits() & shortcuts.bits() == 0;
    if typing && !select && !back {
        return false;
    }

    let rows = i32::from(cx.app().size().1) * 3 / 5 - 6;
    let page = isize::try_from(rows.max(5)).unwrap_or(5);
    let delta = if picker.keybindings.matches("nav_up", key) {
        -1
    } else if picker.keybindings.matches("nav_down", key) {
        1
    } else if picker.keybindings.matches("nav_page_up", key) {
        -page
    } else if picker.keybindings.matches("nav_page_down", key) {
        page
    } else {
        0
    };
    if delta != 0 {
        let last = picker.dialog.row_count().saturating_sub(1);
        let next = picker
            .dialog
            .selected()
            .saturating_add_signed(delta)
            .min(last);
        picker.dialog.select(next);
        let selected = picker.dialog.selected_id().map(str::to_owned);
        render_roles(&mut picker, cx.app(), selected.as_deref());
        return true;
    }
    if picker.keybindings.matches("filter", key) {
        if key.kind == KeyEventKind::Press {
            picker.dialog.focus_field(&picker.dialog.input);
        }
        return true;
    }
    if !back && !select {
        return false;
    }
    if key.kind == KeyEventKind::Press {
        let Screen::Roles { account_id, intent } = &picker.screen else {
            return false;
        };
        let (account_id, intent) = (account_id.clone(), *intent);
        let role = picker.dialog.selected_id().map(str::to_owned);
        if back || role.is_some() {
            cx.app().blur();
            picker.dialog.close();
            picker.show_accounts();
            picker.message("");
        }
        if select && let Some(role) = role {
            drop(picker);
            actions::select_role(state, cx.app(), &account_id, role, intent);
        }
    }
    true
}
