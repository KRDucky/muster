import { act, fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { ConfirmDialog } from './ConfirmDialog';

describe('ConfirmDialog', () => {
  it('runs the action once, with the button disabled until it settles', async () => {
    let finish = () => {};
    const onConfirm = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
    const onOpenChange = vi.fn();
    render(<ConfirmDialog open onOpenChange={onOpenChange} title="Delete #ops?" body="Gone for good." confirmLabel="Delete channel" onConfirm={onConfirm} />);
    const confirm = screen.getByRole('button', { name: 'Delete channel' }) as HTMLButtonElement;
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(confirm.disabled).toBe(true);
    await act(async () => { finish(); });
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it('says why the action failed, and can be confirmed again', async () => {
    const onConfirm = vi.fn().mockRejectedValueOnce(new Error('409')).mockResolvedValue(undefined);
    const onOpenChange = vi.fn();
    render(<ConfirmDialog open onOpenChange={onOpenChange} title="Delete?" body="b" confirmLabel="Delete" onConfirm={onConfirm} />);
    const confirm = screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement;
    await act(async () => { fireEvent.click(confirm); });
    expect(confirm.disabled).toBe(false);
    expect(onOpenChange).not.toHaveBeenCalled();
    expect(screen.getByRole('alert').textContent).toBe('409');
    await act(async () => { fireEvent.click(confirm); });
    expect(onConfirm).toHaveBeenCalledTimes(2);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });
});
