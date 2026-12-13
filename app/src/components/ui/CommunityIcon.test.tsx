import { render, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const iconImage = vi.fn<(id: string) => Promise<Blob>>();
vi.mock('@/services/container', () => ({ services: () => ({ files: { iconImage: (id: string) => iconImage(id) } }) }));
const { CommunityIcon } = await import('./CommunityIcon');

const wrap = (ui: ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{ui}</QueryClientProvider>);

describe('CommunityIcon', () => {
  beforeEach(() => {
    iconImage.mockReset();
    vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: () => 'blob:icon', revokeObjectURL: () => undefined }));
  });

  it('shows initials when there is no icon, without fetching', () => {
    const { container } = wrap(<CommunityIcon name="Weekend Wing" iconId={null} size={40} />);
    expect(container.textContent).toBe('WE');
    expect(container.querySelector('img')).toBeNull();
    expect(iconImage).not.toHaveBeenCalled();
  });

  it('shows the icon once its image loads', async () => {
    iconImage.mockResolvedValue(new Blob(['png']));
    const { container } = wrap(<CommunityIcon name="Weekend Wing" iconId="a|i1" size={40} />);
    await waitFor(() => expect(container.querySelector('img')?.getAttribute('src')).toBe('blob:icon'));
    expect(iconImage).toHaveBeenCalledWith('a|i1');
    expect(container.querySelector('img')?.getAttribute('alt')).toBe('');
  });

  it('falls back to initials when the image cannot be fetched', async () => {
    iconImage.mockRejectedValue(new Error('gone'));
    const { container } = wrap(<CommunityIcon name="Weekend Wing" iconId="a|i1" size={40} />);
    await waitFor(() => expect(iconImage).toHaveBeenCalled());
    await waitFor(() => expect(container.textContent).toBe('WE'));
    expect(container.querySelector('img')).toBeNull();
  });
});
