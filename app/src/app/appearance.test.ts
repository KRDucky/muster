import { describe, expect, it } from 'vitest';
import { appearanceAttributes, applyAppearance } from './appearance';

describe('appearance', () => {
  it('puts every appearance attribute on the root element, replacing earlier values', () => {
    const root = document.createElement('html');
    applyAppearance(root, appearanceAttributes({ accent: 'teal', density: 'comfortable', reducedMotion: false, colorblindSafe: false }, 'dark'));
    applyAppearance(root, appearanceAttributes({ accent: 'rose', density: 'compact', reducedMotion: true, colorblindSafe: true }, 'light'));
    expect(Object.fromEntries([...root.attributes].map((a) => [a.name, a.value]))).toEqual({
      'data-theme': 'light', 'data-accent': 'rose', 'data-density': 'compact', 'data-motion': 'reduce', 'data-cb': 'true',
    });
  });
});
