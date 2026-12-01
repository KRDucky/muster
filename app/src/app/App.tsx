import { useEffect, useState } from 'react';
import * as Tooltip from '@radix-ui/react-tooltip';
import { resolveScale, useSettings } from '@/stores/settingsStore';
import { desktop } from '@/services/container';
import { TitleBar, EditBar, OverviewScopeBar } from '@/components/shell/TitleBar';
import { ConnectionBanner, PictureInPicture, Toasts, VoiceBar } from '@/components/shell/VoiceBar';
import { CommandPalette } from '@/components/shell/CommandPalette';
import { WorkspaceHost } from '@/features/workspaces/WorkspaceHost';
import { ModuleLibrary } from '@/features/workspaces/ModuleLibrary';
import { PreferencesDialog } from '@/features/settings/PreferencesDialog';
import { useShortcuts } from './useShortcuts';

/** Shell layout: title bar, optional edit/scope/connection bars, dock area, voice bar. */
export function App() {
  const s = useSettings();
  const [osTheme, setOsTheme] = useState(desktop().osTheme());
  const [width, setWidth] = useState(window.innerWidth);
  useEffect(() => desktop().onOsThemeChange(setOsTheme), []);
  useEffect(() => { const r = () => setWidth(window.innerWidth); window.addEventListener('resize', r); return () => window.removeEventListener('resize', r); }, []);
  useShortcuts();
  const theme = s.theme === 'system' ? osTheme : s.theme;
  return (
    <Tooltip.Provider>
      <div className="mu-app" data-theme={theme} data-accent={s.accent} data-density={s.density} data-motion={s.reducedMotion ? 'reduce' : 'full'} data-cb={String(s.colorblindSafe)} style={{ zoom: resolveScale(s.scale, width) }}>
        <TitleBar />
        <EditBar />
        <ConnectionBanner />
        <OverviewScopeBar />
        <WorkspaceHost />
        <VoiceBar />
        <CommandPalette />
        <ModuleLibrary />
        <PreferencesDialog />
        <PictureInPicture />
        <Toasts />
      </div>
    </Tooltip.Provider>
  );
}
