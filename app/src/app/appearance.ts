import type { SettingsState } from '@/stores/settingsStore';

/**
 * Theme, accent, density, motion and colour-blind attributes go on `<html>`, not on the app's
 * own element: `body` takes its text colour from the theme tokens, and dialogs, tooltips and
 * menus render in portals outside the app element. Anywhere below `<html>` the tokens then
 * resolve for the chosen theme.
 */
export type Appearance = Pick<SettingsState, 'accent' | 'density' | 'reducedMotion' | 'colorblindSafe'>;

export function appearanceAttributes(settings: Appearance, theme: string): Record<string, string> {
  return {
    'data-theme': theme,
    'data-accent': settings.accent,
    'data-density': settings.density,
    'data-motion': settings.reducedMotion ? 'reduce' : 'full',
    'data-cb': String(settings.colorblindSafe),
  };
}

export function applyAppearance(root: HTMLElement, attributes: Record<string, string>): void {
  for (const [name, value] of Object.entries(attributes)) root.setAttribute(name, value);
}
