// The `secret` settings of an add-on's form (docs/addons.md). Their values never come back from the app.

import type { AddonInfo, SettingField } from '@/bindings'

/** The settings the form saves together; secrets are saved on their own. */
export function plainSettings(fields: SettingField[], values: Record<string, string>): Record<string, string> {
  return Object.fromEntries(fields.filter((f) => f.type !== 'secret' && f.key in values).map((f) => [f.key, values[f.key]!]))
}

/** The host a secret is saved for, or `null`. */
export function savedFor(addon: AddonInfo | null, key: string): string | null {
  return addon?.secrets.find((s) => s.key === key)?.savedFor ?? null
}

/** Whether the form shows another address than the saved one, which a secret would be saved for. */
export function addressEdited(field: SettingField, values: Record<string, string>, saved: Record<string, string>): boolean {
  const key = field.bound_to
  return !!key && (values[key] ?? '').trim() !== (saved[key] ?? '').trim()
}

/** A secret field still waits for its value: the form stays open after saving. */
export function secretsMissing(addon: AddonInfo): boolean {
  return (addon.manifest?.settings ?? []).some((f) => f.type === 'secret' && !savedFor(addon, f.key))
}
