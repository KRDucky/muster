import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const setIcon = vi.fn();
const removeIcon = vi.fn();
vi.mock('@/services/container', () => ({ services: () => ({ files: { setIcon: (...a: unknown[]) => setIcon(...a), removeIcon: (...a: unknown[]) => removeIcon(...a), iconImage: async () => new Blob(['x']) } }) }));
const { IconPicker } = await import('./IconPicker');

const wrap = (ui: ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{ui}</QueryClientProvider>);
const target = { communityId: 'a|k1', groupId: 'a|g1' };
const png = () => new File([new Uint8Array([1])], 'crest.png', { type: 'image/png' });

describe('IconPicker', () => {
  beforeEach(() => { setIcon.mockReset(); removeIcon.mockReset(); });

  it('uploads a chosen image as the icon', async () => {
    setIcon.mockResolvedValue('a|i9');
    const onChanged = vi.fn();
    wrap(<IconPicker target={target} name="Arma" iconId={null} onChanged={onChanged} />);
    const file = png();
    fireEvent.change(screen.getByLabelText('Upload icon'), { target: { files: [file] } });
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(setIcon).toHaveBeenCalledWith(target, file);
    expect(await screen.findByRole('button', { name: 'Remove icon' })).toBeTruthy(); // the new icon, though the caller's props are a snapshot
  });

  it('removes the icon', async () => {
    removeIcon.mockResolvedValue(undefined);
    const onChanged = vi.fn();
    wrap(<IconPicker target={target} name="Arma" iconId="a|i1" onChanged={onChanged} />);
    fireEvent.click(screen.getByRole('button', { name: 'Remove icon' }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(removeIcon).toHaveBeenCalledWith(target);
    expect(screen.queryByRole('button', { name: 'Remove icon' })).toBeNull();
  });

  it('shows why the server refused the image', async () => {
    setIcon.mockRejectedValue(Object.assign(new Error('Icons must be PNG, JPEG, GIF or WebP images'), { code: 'validation_failed' }));
    wrap(<IconPicker target={target} name="Arma" iconId={null} onChanged={vi.fn()} />);
    fireEvent.change(screen.getByLabelText('Upload icon'), { target: { files: [png()] } });
    expect(await screen.findByRole('alert')).toHaveTextContent('Icons must be PNG, JPEG, GIF or WebP images');
  });

  it('follows a new icon from its caller', () => {
    const client = new QueryClient();
    const ui = (iconId: string | null) => <QueryClientProvider client={client}><IconPicker target={target} name="Arma" iconId={iconId} /></QueryClientProvider>;
    const { rerender } = render(ui(null));
    expect(screen.queryByRole('button', { name: 'Remove icon' })).toBeNull();
    rerender(ui('a|i2'));
    expect(screen.getByRole('button', { name: 'Remove icon' })).toBeTruthy();
  });

  it("says the server's upload limit may lower the size cap", () => {
    wrap(<IconPicker target={target} name="Arma" iconId={null} />);
    expect(screen.getByText(/up to 256 KB \(less if the server's upload limit is lower\)/)).toBeTruthy();
  });
});
