import { useEffect, useLayoutEffect, useState } from 'react';
import * as Tooltip from '@radix-ui/react-tooltip';
import { resolveScale, useSettings } from '@/stores/settingsStore';
import { desktop } from '@/services/container';
import { TitleBar, EditBar, OverviewScopeBar } from '@/components/shell/TitleBar';
import { ConnectionBanner, PictureInPicture, Toasts, VoiceBar } from '@/components/shell/VoiceBar';
import { CommandPalette } from '@/components/shell/CommandPalette';
import { WorkspaceHost } from '@/features/workspaces/WorkspaceHost';
import { ModuleLibrary } from '@/features/workspaces/ModuleLibrary';
import { PreferencesDialog } from '@/features/settings/PreferencesDialog';
import { SignInDialog, usePrimarySignInPrompt } from '@/features/servers/SignInDialog';
import { hasUnsavedDocuments } from '@/stores/documentDraftStore';
import { useShortcuts } from './useShortcuts';
import { useActiveCommunityFallback } from './useActiveCommunityFallback';
import { appearanceAttributes, applyAppearance } from './appearance';

/** Shell layout: title bar, optional edit/scope/connection bars, dock area, voice bar. */
export function App() {
  const s = useSettings();
  const [osTheme, setOsTheme] = useState(desktop().osTheme());
  const [width, setWidth] = useState(window.innerWidth);
  useEffect(() => desktop().onOsThemeChange(setOsTheme), []);
  useEffect(() => { const r = () => setWidth(window.innerWidth); window.addEventListener('resize', r); return () => window.removeEventListener('resize', r); }, []);
  useShortcuts();
  usePrimarySignInPrompt(import.meta.env.VITE_API_MODE === 'http');
  useActiveCommunityFallback();
  // Drafts are persisted, but the bridge write is async: warn before the window closes with unsaved documents.
  useEffect(() => { const g = (e: BeforeUnloadEvent) => { if (hasUnsavedDocuments()) e.preventDefault(); }; window.addEventListener('beforeunload', g); return () => window.removeEventListener('beforeunload', g); }, []);
  const theme = s.theme === 'system' ? osTheme : s.theme;
  const { accent, density, reducedMotion, colorblindSafe } = s;
  // Before paint, so the first frame already has the right theme.
  useLayoutEffect(() => {
    applyAppearance(document.documentElement, appearanceAttributes({ accent, density, reducedMotion, colorblindSafe }, theme));
  }, [theme, accent, density, reducedMotion, colorblindSafe]);
  return (
    <Tooltip.Provider>
      <div className="mu-app" style={{ zoom: resolveScale(s.scale, width) }}>
        <TitleBar />
        <p className="mu-tag" style={{ margin: '4px 8px', alignSelf: 'flex-start' }}>{import.meta.env.VITE_API_MODE === 'http' ? 'Live: servers, accounts and communities · areas not wired yet say so' : 'Mock workspace · simulated server and media actions'}</p>
        <EditBar />
        <ConnectionBanner />
        <OverviewScopeBar />
        <WorkspaceHost />
        <VoiceBar />
        <CommandPalette />
        <ModuleLibrary />
        <PreferencesDialog />
        <SignInDialog />
        <PictureInPicture />
        <Toasts />
      </div>
    </Tooltip.Provider>
  );
}
