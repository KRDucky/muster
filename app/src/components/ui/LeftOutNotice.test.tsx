import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useLeftOut } from '@/stores/leftOutStore';
import { LeftOutNotice } from './LeftOutNotice';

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

  it('names the servers that did not answer, and retries the list', () => {
    useLeftOut.getState().set('communities', ['https://a.example', 'https://b.example:8443']);
    const client = show();
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    expect(screen.getByRole('status')).toHaveTextContent("a.example, b.example:8443 didn't answer.");
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['communities'] });
  });

  it('ignores other lists', () => {
    useLeftOut.getState().set('notifications', ['https://a.example']);
    show();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });
});
