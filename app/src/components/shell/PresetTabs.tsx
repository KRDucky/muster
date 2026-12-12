import * as Tabs from '@radix-ui/react-tabs';
import { useShell } from '@/stores/shellStore';
import { PRESET_TABS, isPresetId } from '@/features/workspaces/presets';

/**
 * The four layouts, always visible in the top bar. Arrow keys move between tabs and Enter or a
 * click switches (manual activation, so arrowing past a tab does not rebuild the dock). Hidden on
 * Home, which is not a layout of a community.
 */
export function PresetTabs() {
  const view = useShell((s) => s.view);
  if (view === 'home') return null;
  return (
    <Tabs.Root value={view} activationMode="manual" onValueChange={(v) => { if (isPresetId(v)) useShell.getState().showPreset(v); }}>
      <Tabs.List aria-label="Layout" className="mu-preset-tabs">
        {/* Clicking the tab you are on rebuilds it: the way back to its starting cards. */}
        {PRESET_TABS.map((t) => <Tabs.Trigger key={t.id} value={t.id} className="mu-preset-tab" aria-controls={undefined} onClick={() => { if (t.id === view) useShell.getState().rebuild(); }}>{t.name}</Tabs.Trigger>)}
      </Tabs.List>
    </Tabs.Root>
  );
}
