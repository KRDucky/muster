import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it, vi } from 'vitest';

const later = new Date(Date.now() + 3_600_000).toISOString();
const notifications = {
  list: vi.fn(async () => [{ id: 'n1', kind: 'mention', title: 'Bob mentioned you', body: 'hi', createdAt: '2026-12-11T10:00:00Z', read: false, snoozedUntil: later, target: {} }]),
};
vi.mock('@/services/container', () => ({ services: () => ({ notifications }) }));

const { NotificationsPanel } = await import('./OverviewPanels');

describe('notifications panel', () => {
  it('says all caught up when everything is snoozed', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><NotificationsPanel /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByText('All caught up')).toBeTruthy();
  });
});
