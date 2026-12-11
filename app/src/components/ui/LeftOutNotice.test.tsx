import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useLeftOut } from '@/stores/leftOutStore';

const connect = vi.fn(async () => 'authenticated');
vi.mock('@/services/container', () => ({ services: () => ({ servers: { connect } }) }));
const { LeftOutNotice } = await import('./LeftOutNotice');

function show(client = new QueryClient()) {
  render(<QueryClientProvider client={client}><LeftOutNotice list="communities" queryKey={['communities']} /></QueryClientProvider>);
  return client;
}

describe('LeftOutNotice', () => {
  beforeEach(() => useLeftOut.setState({ byList: {} }));

  it('shows nothing when every server answered', () => {
    useLeftOut.getState().set('communities', []);
    show();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('names the servers that did not answer, and reconnects them to retry the list', async () => {
    useLeftOut.getState().set('communities', ['https://a.example', 'https://b.example:8443']);
    const client = show();
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    expect(screen.getByRole('status')).toHaveTextContent("a.example, b.example:8443 didn't answer.");
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    // Reconnect first: a server marked unreachable is not asked again until it reconnects.
    expect(connect).toHaveBeenCalledWith('https://a.example');
    expect(connect).toHaveBeenCalledWith('https://b.example:8443');
    await waitFor(() => expect(invalidate).toHaveBeenCalledWith({ queryKey: ['communities'] }));
  });

  it('ignores other lists', () => {
    useLeftOut.getState().set('notifications', ['https://a.example']);
    show();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });
});
