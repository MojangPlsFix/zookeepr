// What the window says, by its key in docs/ui/ui-spec.toml, [copy]. ci/test-policy.py (rule `site-demo`) compares every
// line, so a word that changes in the app changes here too. `Demo.say` fills in the names.
"use strict";
Demo.words = {
  "section_pinned": "Pinned",
  "section_attention": "Attention",
  "section_projects": "Projects",
  "section_agents": "Agents",
  "find_in_file": "Find in this file",
  "find_in_changes": "Find in the changes",
  "files_last_opened": "Last opened",
  "modal_edit_project": "Edit project",
  "modal_save": "Save",
  "modal_cancel": "Cancel",
  "modal_icon_label": "Icon",
  "modal_colour_label": "Colour",
  "modal_custom_icon": "Custom…",
  "modal_custom_colour": "Custom",
  "confirm_title_working": "Close a working agent?",
  "confirm_body_working": "{harness} is still working in {worktree}. Closing the tab stops it.",
  "confirm_action_close_tab": "Close tab",
  "confirm_title_running": "Close a running program?",
  "confirm_title_blocked": "Close an agent that waits for you?",
  "confirm_title_remove_worktree": "Remove a worktree?",
  "confirm_body_remove_worktree": "Remove from list hides {worktree}{tabs}; its folder and branch stay. Delete worktree also deletes its folder.",
  "confirm_action_hide_worktree": "Remove from list",
  "confirm_action_delete_worktree": "Delete worktree",
  "confirm_title_discard": "Discard uncommitted changes?",
  "confirm_body_discard": "{worktree} has uncommitted changes. Deleting it anyway discards them.",
  "confirm_action_discard": "Discard and delete",
  "notice_off_list": "{name} removed.",
  "notice_undo": "Undo",
  "notice_dismiss": "Dismiss",
  "palette_new_worktree_path": "New worktree ›",
  "create_branch_row": "Create branch {name} from {base}",
  "open_worktree_end": "Open worktree",
  "harness_names": [
    "Shell",
    "Claude Code",
    "Codex",
    "omp",
    "Pi",
    "OpenCode",
    "Copilot"
  ],
  "toast_title_blocked": "{worktree} waits for you",
  "notice_place": "{project} · {env}",
  "toast_title_done": "{worktree} is done",
  "toast_title_error": "{worktree} hit an error",
  "action_mark_unread": "Mark as unread",
  "action_mark_read": "Mark everything as read",
  "restart_agent": [
    [
      "Restart a working agent?",
      "{harness} is still working in {worktree}."
    ],
    [
      "Restart an agent that waits for you?",
      "{harness} waits for you in {worktree}."
    ],
    [
      "Restart the agent?",
      "{program} runs in the background of its shell."
    ]
  ],
  "palette_tab_to_worktree": "Move tab to worktree",
  "close_others_title": "Close the other tabs?",
  "tooltip_unpin_tab": "Unpin tab",
  "settings_copied": "Copied",
  "tray_counts": [
    "1 waits for you",
    "{n} wait for you",
    "{n} working",
    "{n} resuming",
    "{n} done"
  ],
  "tooltip_hide_panel": "Hide panel  Ctrl+Shift+B",
  "tooltip_show_panel": "Show panel  Ctrl+Shift+B",
  "tooltip_close_tab": "Close tab  Ctrl+Shift+W",
  "tooltip_new_tab": "New tab  Ctrl+Shift+T",
  "tooltip_search": "Search everything  Ctrl+Shift+O",
  "tooltip_fold": [
    "Fold  F",
    "Unfold  F"
  ],
  "menu_rows": [
    "Edit…",
    "Environment variables…",
    "Copy path",
    "Copy relative path",
    "Copy branch",
    "Move to worktree…",
    "Pin",
    "Unpin",
    "Close others",
    "Close",
    "Remove…",
    "Open",
    "Fold",
    "Unfold",
    "Stage",
    "Unstage",
    "Give to agent…",
    "Show as list",
    "Show as tree"
  ],
  "modal_edit_worktree": "Edit worktree",
  "modal_edit_tab": "Edit tab",
  "tooltip_go": [
    "Back to {place}",
    "Forward to {place}"
  ],
  "tooltip_nowhere": [
    "Nowhere to go back to",
    "Nowhere to go forward to"
  ],
  "variables_title": "Environment variables",
  "variables_for": [
    "For",
    "New terminals and agents get them.",
    "Its new terminals and agents get them."
  ],
  "variables_places": [
    "All terminals",
    "Project {name}",
    "Worktree {project} › {name}"
  ],
  "variables_find": "Find a variable",
  "variables_add": "Add",
  "variables_hidden": "hidden",
  "variables_name": "Name",
  "variables_value": "Value",
  "variables_named": "For {place}",
  "modal_own": [
    "Add variable",
    "Edit variable",
    "Add program",
    "Edit program"
  ],
  "variables_kept": "Kept as plain text in config.toml.",
  "variables_set_for": "Set for {whose}.",
  "variables_own": "Change it here"
};
Demo.say = (key, names = {}) => (Demo.words[key] || key).replace(/\{(\w+)\}/g, (all, name) => names[name] ?? all);
