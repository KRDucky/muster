import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Emote } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const K = `${A}|k1`;
let list: Emote[] = [];
const files = {
  listEmotes: vi.fn(async () => list),
  emoteImage: vi.fn(async () => new Blob([new Uint8Array([137, 80])], { type: 'image/png' })),
  addEmote: vi.fn(), renameEmote: vi.fn(), deleteEmote: vi.fn(async () => undefined),
  storage: vi.fn(async () => ({ usedBytes: 1024 ** 2, quotaBytes: 5 * 1024 ** 3, maxUploadBytes: 25 * 1024 ** 2 })),
};
vi.mock('@/services/container', () => ({ services: () => ({ files }) }));
const { EmotePicker, useEmoteImages } = await import('./emotes');
const { EmotesTab } = await import('@/features/administration/EmotesTab');

const wrap = (ui: React.ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
const emote = (id: string, name: string): Emote => ({ id: `${A}|${id}`, communityId: K, name, animated: false });

beforeEach(() => { vi.clearAllMocks(); list = [emote('e1', 'o7')]; vi.spyOn(window, 'confirm').mockReturnValue(true); });

function Names({ communityId }: { communityId: string }) {
  const images = useEmoteImages(communityId);
  return <output>{[...images.entries()].map(([n, src]) => `${n}=${src.slice(0, 14)}`).join(',')}</output>;
}

describe('emotes', () => {
  it("loads a community's emote pictures by name", async () => {
    wrap(<Names communityId={K} />);
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe('o7=data:image/png'));
    expect(files.emoteImage).toHaveBeenCalledWith(`${A}|e1`);
  });

  it('inserts the picked emote', async () => {
    const onPick = vi.fn();
    wrap(<EmotePicker communityId={K} onPick={onPick} />);
    fireEvent.click(screen.getByRole('button', { name: 'Insert emote' }));
    fireEvent.click(await screen.findByRole('button', { name: ':o7:' }));
    expect(onPick).toHaveBeenCalledWith(':o7:');
  });
});

describe('emotes administration', () => {
  it('adds an emote with its name and picture', async () => {
    files.addEmote.mockResolvedValue(emote('e2', 'gg'));
    wrap(<EmotesTab communityId={K} />);
    expect(await screen.findByText(/1\.0 MB of 5\.0 GB used/)).toBeTruthy();
    const image = new File([new Uint8Array([1])], 'gg.png', { type: 'image/png' });
    fireEvent.change(screen.getByLabelText('Emote name'), { target: { value: 'gg' } });
    fireEvent.change(screen.getByLabelText('Emote picture'), { target: { files: [image] } });
    fireEvent.click(screen.getByRole('button', { name: 'Add emote' }));
    await waitFor(() => expect(files.addEmote).toHaveBeenCalledWith(K, 'gg', image));
  });

  it('shows why an emote was refused', async () => {
    files.addEmote.mockRejectedValue(new ApiError('conflict', 'An emote named gg already exists.', 409));
    wrap(<EmotesTab communityId={K} />);
    fireEvent.change(await screen.findByLabelText('Emote name'), { target: { value: 'gg' } });
    fireEvent.change(screen.getByLabelText('Emote picture'), { target: { files: [new File(['x'], 'gg.png')] } });
    fireEvent.click(screen.getByRole('button', { name: 'Add emote' }));
    expect((await screen.findByRole('alert')).textContent).toContain('already exists');
  });

  it('renames and deletes', async () => {
    files.renameEmote.mockResolvedValue(emote('e1', 'salute'));
    wrap(<EmotesTab communityId={K} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Rename :o7:' }));
    fireEvent.change(screen.getByLabelText('New name for :o7:'), { target: { value: 'salute' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(files.renameEmote).toHaveBeenCalledWith(`${A}|e1`, 'salute'));
    fireEvent.click(screen.getByRole('button', { name: 'Delete :o7:' }));
    await waitFor(() => expect(files.deleteEmote).toHaveBeenCalledWith(`${A}|e1`));
  });
});
