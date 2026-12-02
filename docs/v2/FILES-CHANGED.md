# Files added, changed and removed

Copy `app/` from this archive over the repository's `app/`, then run the removals below. Everything else in the repository stays as it is.

## Added
- app/src/types/capabilities.ts
- app/src/types/capabilities.test.ts
- app/src/lib/hotkeys.ts
- app/src/lib/hotkeys.test.ts
- app/src/components/ui/ServerGates.tsx
- app/src/components/ui/HotkeyInput.tsx
- app/src/features/discovery/DiscoverPanel.tsx (replaces features/federation/DiscoverPanel.tsx)
- app/src/features/servers/ServerPanels.tsx
- app/src/features/voice/TransmitTargetsPanel.tsx
- app/src/features/calendar/EventEditorDialog.tsx
- app/src/features/documents/editorExtensions.ts
- app/src/features/documents/markdown.test.ts
- app/src/features/workspaces/modules.ts
- app/src/features/workspaces/persistence.ts
- app/src/features/workspaces/persistence.test.ts
- app/src/mocks/serverData.ts
- app/src/stores/serverStore.ts
- app/src/stores/serverStore.test.ts
- app/src/stores/documentDraftStore.ts
- app/src/stores/documentDraftStore.test.ts

## Changed
- app/.gitignore, app/package.json (description only), app/tsconfig.app.json, app/tsconfig.node.json
- app/README.md, app/docs/DECISIONS.md, app/docs/DEPENDENCIES.md, app/docs/FEATURES.md, app/docs/INTEGRATION.md
- app/src/main.tsx, app/src/app/App.tsx, app/src/app/useShortcuts.ts
- app/src/components/ui/primitives.tsx
- app/src/components/shell/CommandPalette.tsx, TitleBar.tsx, VoiceBar.tsx
- app/src/features/administration/AdministrationPanel.tsx (copy only)
- app/src/features/calendar/CalendarPanels.tsx, dates.ts
- app/src/features/channels/ChannelPanel.tsx, ChannelViews.tsx
- app/src/features/communities/CommunityPanels.tsx
- app/src/features/documents/DocumentPanels.tsx
- app/src/features/messaging/DirectMessagesPanel.tsx (import only)
- app/src/features/settings/PreferencesDialog.tsx
- app/src/features/streaming/StreamingPanels.tsx (import only)
- app/src/features/voice/ShareDialog.tsx, VoicePanels.tsx
- app/src/features/workspaces/ModuleLibrary.tsx, WorkspaceHost.tsx, actions.ts, layout.ts, presets.ts, registry.tsx, workspace.test.ts
- app/src/hooks/queries.ts
- app/src/mocks/data.ts, mockMedia.ts, mockServices.ts
- app/src/services/container.ts, media.ts, types.ts
- app/src/stores/sessionStore.ts, settingsStore.ts
- app/src/types/models.ts, workspace.ts

## Removed
```bash
cd app
git rm -r src/features/federation
git rm vite.config.js vite.config.d.ts
# compiled tsc output committed next to the sources (Vite resolves .js before .ts)
git ls-files 'src/**/*.js' 'src/**/*.d.ts' | xargs git rm
```

## Not touched
`app/package-lock.json`, `app/.oxlintrc.json`, `app/vite.config.ts`, `app/src-tauri/`, `prototype/`, `design-source/`, the Rust server, database migrations, GitHub Actions and deployment configuration.

## Design prototypes (updated)
- `design-source/v2/Muster v2.dc.html`: Lucide icons (through `mu-icon.js`, which maps the prototype's Material names to Lucide); event create, edit and delete; hotkey conflict warnings, with transmit-target hotkeys rebindable in Settings › Shortcuts; discard for unpublished document changes.
- `design-source/v2/Muster Admin.dc.html`: Lucide icons.
- `design-source/v2/mu-icon.js`, `support.js`: runtime files the prototypes load. Opens in a browser as-is.

## Reference only (not part of the build)
- `reference/v2-migration/app-src-v2/`: the temporary V2 type and contract drafts, now consolidated into the production directories above.
- `reference/v2-migration/design-source-v2/`: the original approved V2 design export, unchanged (Material Symbols).
