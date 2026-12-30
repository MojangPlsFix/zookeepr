//! The `query` snapshot the test driver reads: window, tabs, panel, palette and ui ids (JSON).

use super::*;

/// A status glyph as the journeys name it (`blocked`, `done`, …); `null` without one.
fn status_name(status: Option<crate::vm::tabs::TabStatus>) -> Value {
    status.map_or(Value::Null, |s| Value::String(format!("{s:?}").to_lowercase()))
}

impl Driver {
    /// Notes the environment selected when the notice, a dialog or the palette appears (or changes); run after each
    /// turn of work, so an overlay is seen before a later request switches the environment.
    pub(super) fn observe(&mut self) {
        let root = self.root();
        let (now, env) = self.cx.update(|cx| {
            let r = root.read(cx);
            let now = [
                r.notice().map(|n| n.text.clone()),
                r.dialog(cx).map(|d| format!("{}\n{}", d.title, d.body)),
                r.palette().map(|p| format!("{:?}", p.read(cx).palette().mode())),
            ];
            (now, r.selected_env().map(str::to_owned))
        });
        for (seen, now) in self.overlays.iter_mut().zip(now) {
            if seen.0 != now {
                *seen = (now.clone(), now.and(env.clone()));
            }
        }
    }

    /// `$.facts.opened_in`.
    fn opened_in(&self) -> Value {
        let [notice, dialog, palette] = &self.overlays;
        json!({"notice": notice.1, "dialog": dialog.1, "palette": palette.1})
    }

    pub(super) fn query(&mut self) -> Value {
        let window = self.window();
        let root = self.root();
        let app = self.app.clone();
        let exiting = self.exiting();
        let ids: Vec<Value> = self
            .ids
            .iter()
            .map(|r| {
                let (x, y, w, h) = rect(r);
                json!({"id": r.id.as_ref(), "x": x, "y": y, "w": w, "h": h, "visible": r.visible})
            })
            .collect();
        let focus = window.and_then(|w| self.cx.update_window(w, |_, window, _| window.is_window_active()).ok());
        let window_size = window.and_then(|w| {
            self.cx
                .update_window(w, |_, window, _| {
                    let s = window.viewport_size();
                    [f32::from(s.width), f32::from(s.height)]
                })
                .ok()
        });
        let banner = window
            .and_then(|w| {
                self.cx
                    .update_window(w, |_, _, cx| root.update(cx, |r, cx| r.banner(cx)))
                    .ok()
            })
            .flatten();
        let mut state = self.cx.update(|cx| {
            let r = root.read(cx);
            let active = r.active_tab().map(str::to_owned);
            let tabs: Vec<Value> = r
                .tab_ids(cx)
                .into_iter()
                .map(|id| {
                    let title = r
                        .terminals()
                        .iter()
                        .find(|t| t.id.as_str() == id)
                        .map(|t| t.title.as_str());
                    let mirror = r.terminal_view(&id).map(|v| {
                        let v = v.read(cx);
                        let text = v.text(SCREEN_LINES).unwrap_or_default();
                        (v.paints(), v.holds_render(), v.pictures_drawn(), text)
                    });
                    tab_entry(
                        &id,
                        title,
                        active.as_deref() == Some(id.as_str()),
                        mirror.as_ref().map(|(paints, render, pictures, text)| MirrorFacts {
                            paints: *paints,
                            render: *render,
                            pictures: *pictures,
                            text,
                        }),
                    )
                })
                .collect();
            let view = active.as_deref().and_then(|id| r.terminal_view(id));
            let screen: Option<Vec<String>> = view
                .as_ref()
                .and_then(|v| v.read(cx).text(SCREEN_LINES).ok())
                .map(|text| screen_lines(&text));
            // A driver types once the terminal takes it, as a user does who sees which one is there.
            let input_held = view.as_ref().map(|v| {
                let view = v.read(cx);
                view.input_held() || view.is_deaf(cx)
            });
            let selection = view.as_ref().and_then(|v| v.read(cx).selection_text().ok().flatten());
            let palette = r.palette().map(|p| {
                let p = p.read(cx).palette();
                json!({
                    "query": p.query(),
                    "results": p
                        .results()
                        .iter()
                        .filter_map(|x| p.items().get(x.index).map(|item| item.id.as_ref()))
                        .collect::<Vec<_>>(),
                    "ends": p
                        .results()
                        .iter()
                        .filter_map(|x| p.items().get(x.index).map(|item| item.end.as_deref()))
                        .collect::<Vec<_>>(),
                    "selected": p.selected().map(|item| item.id.as_ref()),
                    "path": p.mode().path(),
                    "error": p.error(),
                })
            });
            let menu = r.menu().map(|menu| {
                let menu = menu.read(cx);
                json!({
                    "rows": menu.items().iter().map(|item| item.id.as_ref()).collect::<Vec<_>>(),
                    "titles": menu.items().iter().map(|item| item.title.as_ref()).collect::<Vec<_>>(),
                    "marked": menu.items().get(menu.marked()).map(|item| item.id.as_ref()),
                })
            });
            let rail: Vec<Value> = r
                .rail_envs(cx)
                .into_iter()
                .map(|e| {
                    json!({"id": e.id, "name": e.name, "state": format!("{:?}", e.state), "selected": e.selected,
                           "badge": e.badge(), "tooltip": e.tooltip.title, "tooltip_note": e.tooltip.note})
                })
                .collect();
            let projects_view = r.projects().read(cx);
            let tree = projects_view.tree();
            let marks = projects_view.status();
            let worktrees: Vec<Value> = tree
                .worktrees()
                .iter()
                .map(|w| {
                    json!({"id": w.id.as_str(), "branch": w.branch, "path": w.path.as_str(), "main": w.main,
                           "status": status_name(marks.glyph(w.id.as_str()))})
                })
                .collect();
            let strip: Vec<Value> = r
                .strip_tabs(cx)
                .into_iter()
                .map(|t| json!({"id": t.id, "title": t.title, "status": status_name(t.status)}))
                .collect();
            let sessions = r.sessions_now(cx);
            let session_row = |s: &crate::vm::agents::Session| {
                json!({"env": s.env, "tab": s.tab, "worktree": s.worktree, "harness": s.harness.name(),
                       "status": status_name(s.status), "since_ms": s.since_ms})
            };
            let attention: Vec<Value> = crate::vm::agents::attention(&sessions)
                .into_iter()
                .map(session_row)
                .collect();
            let agents: Vec<Value> = crate::vm::agents::agents(&sessions)
                .into_iter()
                .map(session_row)
                .collect();
            let skills = r.skills_page(cx).map(|page| {
                use crate::vm::skills::{Body, status_label};
                let sections: Vec<Value> = page
                    .sections()
                    .iter()
                    .map(|sec| {
                        let rows: Vec<Value> = match &sec.body {
                            Body::Rows(rows) => rows
                                .iter()
                                .map(|row| {
                                    let shown = sec.shown(&row.key).unwrap_or_default();
                                    json!({"harness": row.key, "paths": row.paths,
                                           "status": status_label(row.state), "note": row.note,
                                           "action": row.action.map(|a| a.label()), "error": row.error,
                                           "version": shown.version, "update": shown.word()})
                                })
                                .collect(),
                            _ => Vec::new(),
                        };
                        json!({"env": sec.env, "rows": rows})
                    })
                    .collect();
                sections
            });
            let (error_rows, unseen) = r.errors_shown(cx);
            let error_rows = error_rows.map(|rows| {
                let row = |row: &crate::vm::errors::Row| {
                    json!({"message": row.message, "crash": row.crash, "detail": row.detail, "report": row.report})
                };
                rows.iter().map(row).collect::<Vec<Value>>()
            });
            let dialog = r.dialog(cx).map(|d| {
                json!({"title": d.title, "body": r.dialog_body(cx), "action": d.confirm, "option": d.option.as_ref().map(|choice| &choice.label),
                       "alternate": d.alternate.as_ref().map(|a| a.label.clone())})
            });
            // What the field holds is told to nobody.
            let ask = r.ask_view().map(|view| {
                let sheet = view.read(cx).sheet();
                json!({"title": sheet.title, "body": sheet.body, "quote": sheet.quote, "again": sheet.again,
                       "facts": sheet.facts, "command": sheet.command, "field": sheet.field.map(|f| f.name),
                       "confirm": sheet.confirm, "cancel": sheet.cancel})
            });
            let notice = r
                .notice()
                .map(|n| json!({"kind": format!("{:?}", n.kind), "text": n.text}));
            let usage = r.usage_store().map(|store| {
                use crate::vm::rail::UsageReading;
                use crate::vm::usage::{Body, Popover, shown_percent};
                let rail: Vec<Value> = r
                    .usage_inputs(cx)
                    .into_iter()
                    .map(|u| {
                        let value = match u.reading {
                            UsageReading::Percent(p) => json!(format!("{}%", shown_percent(p, u.remaining))),
                            UsageReading::Error => Value::Null,
                        };
                        json!({"provider": u.provider, "value": value, "short": u.short,
                               "tooltip": u.tooltip.title, "note": u.tooltip.note})
                    })
                    .collect();
                let popover = r.usage_popover().map(|p| {
                    let Popover {
                        provider,
                        account,
                        ago,
                        body,
                        others,
                    } = p.read(cx).model();
                    let others: Vec<&str> = others.iter().map(|other| other.account.as_str()).collect();
                    match body {
                        Body::Lines(lines) => {
                            let lines: Vec<Value> = lines
                                .iter()
                                .map(|l| json!({"label": l.label, "value": l.value, "reset": l.reset}))
                                .collect();
                            json!({"provider": provider, "account": account, "ago": ago, "lines": lines, "others": others})
                        }
                        Body::Reason(reason) => {
                            json!({"provider": provider, "account": account, "ago": ago, "reason": reason, "others": others})
                        }
                    }
                });
                json!({"rail": rail, "popover": popover, "throttled": store.throttled(),
                       "answers": store.answers(), "readings": store.readings()})
            });
            let update = r.updates().map(|u| {
                let card = u.card();
                json!({"title": card.as_ref().map(|c| &c.title), "points": card.as_ref().map(|c| &c.points),
                       "note": card.as_ref().and_then(|c| c.note.as_ref()),
                       "action": card.as_ref().and_then(|c| c.action).map(crate::vm::update::Action::label),
                       "open": r.update_card().is_some()})
            });
            json!({
                "title": r.title(cx),
                "phase": r.phase().map(phase_name),
                "core_pid": r.core_pid(),
                "tabs": tabs,
                "strip": strip,
                "attention": attention,
                "agents": agents,
                "active_tab": active,
                "screen": screen,
                "input_held": input_held,
                "selection": selection,
                "palette": palette,
                "menu": menu,
                "prompt_open": r.palette().is_some_and(|p| p.read(cx).palette().mode().path().is_some()),
                "rail": rail,
                "activations": r.activations(),
                "window_open": app.read(cx).lifecycle().window_open(),
                "quit": r.quit_progress().map(|q| format!("{q:?}")),
                "projects": tree.projects().iter().map(|p| p.project.id.as_str()).collect::<Vec<_>>(),
                "worktrees": worktrees,
                "selected_worktree": tree.selected().map(|w| w.id.as_str()),
                "zoom": {"terminal": r.zoom().terminal.step(), "ui": r.zoom().ui.step()},
                "dialog": dialog,
                "ask": ask,
                "skills": skills,
                "errors": {"unseen": unseen, "rows": error_rows},
                "notice": notice,
                "usage": usage,
                "update": update,
                "facts": r.e2e_facts(cx),
                "icon_pictures": crate::ui::picture::far_held(cx),
            })
        });
        let (menu, tooltip, attention) = self.cx.update(|cx| {
            let view = app.read(cx).root().read(cx).tray_view();
            let text = |row: &Row| match row.kind {
                Kind::Separator => "-".to_owned(),
                _ => row.text.clone(),
            };
            let menu: Vec<String> = view.rows.iter().map(text).collect();
            (menu, view.tooltip(TITLE), view.attention)
        });
        state["window"] = json!(window.map(|_| json!({"size": window_size})));
        state["focus"] = json!(focus);
        state["ids"] = Value::Array(ids);
        state["banners"] = json!(banner.iter().map(|b| b.key()).collect::<Vec<_>>());
        state["tray_menu"] = json!(menu);
        let host = self.cx.update(|cx| app.read(cx).lifecycle().host());
        state["tray"] = json!({
            "kind": self.tray,
            "host": host == TrayHost::Present,
            "icon": !self.exited.get(),
            "tooltip": tooltip,
            "attention": attention,
        });
        // E2E.md §2.6's lists, from the facts; `opened_in`: the environment selected when the open notice, dialog
        // and palette first showed (`Driver::observe`).
        let facts = &state["facts"];
        let attention = facts["attention"].clone();
        let agents = facts["agents"].clone();
        let views: Vec<Value> = facts["envs"]
            .as_array()
            .map(|envs| {
                envs.iter()
                    .map(|e| json!({"env": e["id"], "view": e["app_view"]}))
                    .collect()
            })
            .unwrap_or_default();
        state["attention"] = attention;
        state["agents"] = agents;
        state["app_view_sent"] = Value::Array(views);
        if state["facts"].is_object() {
            state["facts"]["opened_in"] = self.opened_in();
        }
        state["toasts"] = Value::Array(self.toasts.borrow().clone());
        state["platform_log"] = Value::Array(self.platform_log.borrow().clone());
        state["exiting"] = json!(exiting);
        state
    }
}
