import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { MODULES } from './modules';
import { dockviewComponents } from './registry';

describe('module registry', () => {
  it('has unique module ids with sane minimum sizes', () => {
    expect(new Set(MODULES.map((m) => m.id)).size).toBe(MODULES.length);
    MODULES.forEach((m) => { expect(m.minWidth).toBeGreaterThanOrEqual(200); expect(m.minHeight).toBeGreaterThanOrEqual(100); });
  });
  it('registers a component for every module', () => {
    expect(Object.keys(dockviewComponents).sort()).toEqual(MODULES.map((m) => m.id).sort());
  });
});

describe('modules without a live backend', () => {
  afterEach(() => { vi.unstubAllEnvs(); });
  it('objectives says it is not available on a live server', () => {
    vi.stubEnv('VITE_API_MODE', 'http');
    const Objectives = dockviewComponents.objectives;
    render(<QueryClientProvider client={new QueryClient()}><Objectives {...({ params: {} } as unknown as IDockviewPanelProps<ModuleParams>)} /></QueryClientProvider>);
    expect(screen.getByText('Not available on this server yet')).toBeTruthy();
    expect(screen.queryByText('Rendezvous at Pyro Gateway')).toBeNull();
  });
});
