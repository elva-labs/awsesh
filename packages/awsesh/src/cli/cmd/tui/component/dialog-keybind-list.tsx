import { createSignal } from "solid-js"
import type { KeybindsConfig } from "../context/config"
import { useKeybind } from "../context/keybind"
import { useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"
import { DialogKeybindEdit } from "./dialog-keybind-edit"

interface KeybindInfo {
  key: keyof KeybindsConfig
  label: string
  category: string
}

const keybindDefinitions: KeybindInfo[] = [
  { key: "leader", label: "Leader Key", category: "Core" },
  { key: "quit", label: "Quit", category: "Core" },
  { key: "back", label: "Back / Cancel", category: "Core" },
  { key: "help", label: "Help", category: "Core" },
  { key: "command_list", label: "Command List", category: "Core" },

  { key: "nav_up", label: "Navigate Up", category: "Navigation" },
  { key: "nav_down", label: "Navigate Down", category: "Navigation" },
  { key: "nav_left", label: "Navigate Left / Collapse", category: "Navigation" },
  { key: "nav_right", label: "Navigate Right / Expand", category: "Navigation" },
  { key: "nav_page_up", label: "Page Up", category: "Navigation" },
  { key: "nav_page_down", label: "Page Down", category: "Navigation" },
  { key: "select", label: "Select / Toggle Section", category: "Navigation" },

  { key: "filter", label: "Filter", category: "Actions" },
  { key: "refresh", label: "Refresh", category: "Actions" },
  { key: "settings", label: "Settings", category: "Actions" },
  { key: "browser_open", label: "Open in Browser", category: "Actions" },

  { key: "profile_set", label: "Set CLI Profile", category: "AWS" },
  { key: "profile_clear", label: "Clear CLI Profile", category: "AWS" },
  { key: "session_add", label: "Add SSO Session", category: "Sessions" },
  { key: "access_sets", label: "Access Sets", category: "Access Sets" },
  { key: "access_set_add", label: "Create Set or Add Profile", category: "Access Sets" },
  { key: "access_set_edit", label: "Profile Actions", category: "Access Sets" },
  { key: "access_set_delete", label: "Remove Selected Profile or Access Set", category: "Access Sets" },
  { key: "access_set_open", label: "Assume Access Set", category: "Access Sets" },
  { key: "workspace", label: "Workspace", category: "Workspace" },
  { key: "workspace_create", label: "Create Workspace Binding", category: "Workspace" },
  { key: "workspace_edit", label: "Edit Workspace Binding", category: "Workspace" },
  { key: "workspace_assume", label: "Assume Workspace", category: "Workspace" },
  { key: "workspace_map", label: "Map Shared Organization", category: "Workspace" },
  { key: "workspace_trust", label: "Trust Workspace", category: "Workspace" },
  { key: "session_edit", label: "Edit SSO Session", category: "Sessions" },
  { key: "session_delete", label: "Delete SSO Session", category: "Sessions" },

  { key: "region_set", label: "Set Region", category: "AWS" },
  { key: "role_list", label: "List Roles", category: "AWS" },
  { key: "account_favorite", label: "Toggle Favorite Account", category: "AWS" },
  { key: "account_group", label: "Move Account to Group", category: "AWS" },
]

export function DialogKeybindList() {
  const keybind = useKeybind()
  const dialog = useDialog()
  const [, setRefresh] = createSignal(0)

  function getOptions(): DialogSelectOption<keyof KeybindsConfig>[] {
    return keybindDefinitions.map((def) => ({
      title: def.label,
      value: def.key,
      category: def.category,
      footer: keybind.print(def.key),
    }))
  }

  function showList() {
    dialog.replace(DialogKeybindList)
  }

  function handleSelect(opt: DialogSelectOption<keyof KeybindsConfig>) {
    const def = keybindDefinitions.find((d) => d.key === opt.value)
    if (!def) return

    dialog.replace(DialogKeybindEdit, {
      keybindKey: def.key,
      label: def.label,
      onSave: () => {
        setRefresh((n) => n + 1)
      },
      onBack: showList,
    })
  }

  return (
    <DialogSelect
      title="Keybinds"
      options={getOptions()}
      placeholder="Search keybinds..."
      onSelect={handleSelect}
    />
  )
}
