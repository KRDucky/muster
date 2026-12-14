import { useEffect, useLayoutEffect, useState } from 'react';
import * as Tooltip from '@radix-ui/react-tooltip';
import { resolveScale, useSettings } from '@/stores/settingsStore';
import { desktop } from '@/services/container';
import { TitleBar } from '@/components/shell/TitleBar';
import { ConnectionBanner, PictureInPicture, Toasts, VoiceBar } from '@/components/shell/VoiceBar';
import { CommandPalette } from '@/components/shell/CommandPalette';
import { WorkspaceHost } from '@/features/workspaces/WorkspaceHost';
import { useNarrow } from '@/features/workspaces/narrow';
import { CommunityRail } from '@/components/shell/CommunityRail';
import { PreferencesDialog } from '@/features/settings/PreferencesDialog';
import { SignInDialog, usePrimarySignInPrompt } from '@/features/servers/SignInDialog';
import { InviteLanding } from '@/features/communities/InviteLanding';
import { ChannelLanding } from '@/features/communities/ChannelLanding';
import { hasUnsavedDocuments } from '@/stores/documentDraftStore';
import { useQueryClient } from '@tanstack/react-query';
import type { User } from '@/types/models';
import { qk } from '@/hooks/queries';
import { originOf } from '@/services/http/scopedId';
import { useShortcuts } from './useShortcuts';
import { useActiveCommunityFallback } from './useActiveCommunityFallback';
import { appearanceAttributes, applyAppearance } from './appearance';

/** Shell layout: title bar, optional edit/scope/connection bars, dock area, voice bar. */
export function App() {
  const s = useSettings();
  const narrow = useNarrow();
  const [osTheme, setOsTheme] = useState(desktop().osTheme());
  const [width, setWidth] = useState(window.innerWidth);
  useEffect(() => desktop().onOsThemeChange(setOsTheme), []);
  useEffect(() => { const r = () => setWidth(window.innerWidth); window.addEventListener('resize', r); return () => window.removeEventListener('resize', r); }, []);
  useShortcuts();
  usePrimarySignInPrompt(import.meta.env.VITE_API_MODE === 'http');
  useActiveCommunityFallback();
  // Drafts are persisted, but the bridge write is async: warn before the window closes with unsaved documents.
  // Another account's drafts are not this person's work; a draft whose account is unknown now still counts.
  const qc = useQueryClient();
  useEffect(() => {
    const signedInAs = (owner: string) => qc.getQueryData<User>(qk.me(originOf(owner)))?.id;
    const g = (e: BeforeUnloadEvent) => { if (hasUnsavedDocuments(signedInAs)) e.preventDefault(); };
    window.addEventListener('beforeunload', g);
    return () => window.removeEventListener('beforeunload', g);
  }, [qc]);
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
        <ConnectionBanner />
        <div className="mu-shell-row">
          {!narrow && <CommunityRail />}
          <WorkspaceHost />
        </div>
        <VoiceBar />
        <CommandPalette />
        <PreferencesDialog />
        <SignInDialog />
        <InviteLanding />
        <ChannelLanding />
        <PictureInPicture />
        <Toasts />
      </div>
    </Tooltip.Provider>
  );
}
