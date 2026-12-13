import { describe, expect, it, vi } from 'vitest';
import { acrossServers, readAllPages } from './acrossServers';

const A = 'https://a.example';
const B = 'https://b.example';

describe('lists across servers', () => {
  it('keeps the servers that answered and reports the rest', async () => {
    const report = vi.fn();
    const items = await acrossServers([A, B], async (o) => { if (o === B) throw new Error('down'); return [`${o}:1`, `${o}:2`]; }, report);
    expect(items).toEqual([`${A}:1`, `${A}:2`]);
    expect(report).toHaveBeenCalledWith([B]);
  });

  it('keeps server order, and reports none failed', async () => {
    const report = vi.fn();
    expect(await acrossServers([B, A], async (o) => [o], report)).toEqual([B, A]);
    expect(report).toHaveBeenCalledWith([]);
  });

  it('fails only when every server failed', async () => {
    const report = vi.fn();
    await expect(acrossServers([A, B], async () => { throw new Error('down'); }, report)).rejects.toThrow('down');
    expect(report).toHaveBeenCalledWith([A, B]);
  });

  it('is empty with no signed-in server', async () => {
    const report = vi.fn();
    expect(await acrossServers([], async () => ['x'], report)).toEqual([]);
    expect(report).toHaveBeenCalledWith([]);
  });
});

describe('reading every page', () => {
  it('follows nextCursor to the end', async () => {
    const load = vi.fn(async (cursor: string | null) => (cursor === null ? { items: [1, 2], nextCursor: 'c2' } : { items: [3], nextCursor: null }));
    expect(await readAllPages(load)).toEqual([1, 2, 3]);
    expect(load.mock.calls.map(([c]) => c)).toEqual([null, 'c2']);
  });

  it('stops at the page bound, and says the list was cut short', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const load = vi.fn(async () => ({ items: [0], nextCursor: 'again' }));
    expect(await readAllPages(load, 3)).toEqual([0, 0, 0]);
    expect(load).toHaveBeenCalledTimes(3);
    expect(warn).toHaveBeenCalledWith(expect.stringContaining('3 pages'));
    warn.mockRestore();
  });

  it('says nothing when the list ends within the bound', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    await readAllPages(async () => ({ items: [0], nextCursor: null }), 1);
    expect(warn).not.toHaveBeenCalled();
    warn.mockRestore();
  });
});
