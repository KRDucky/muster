import { fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';
import type { Channel, Community, GameGroup } from '@/types/models';
import { GroupPicker, GroupStrip, groupActivity } from './GroupStrip';

const K = 'a|k1';
const community = { id: K, name: 'Vanguard', myRole: 'Owner' } as Community;
const group = (id: string, name: string, channelIds: string[]) => ({ id, communityId: K, name, game: null, categories: [{ id: `${id}-cat`, name: 'Text', channelIds }] }) as unknown as GameGroup;
const groups = [group(`${K}#community`, 'Community', ['c1']), group('a|g1', 'Star Citizen', ['c2']), group('a|g2', 'Helldivers 2', ['c3'])];
const channel = (id: string, unreadCount = 0, mentionCount = 0) => ({ id, unreadCount, mentionCount }) as Channel;

const strip = (props: Partial<Parameters<typeof GroupStrip>[0]> = {}) =>
  render(<QueryClientProvider client={new QueryClient()}><GroupStrip community={community} groups={groups} channels={[]} selectedId={`${K}#community`} onSelect={vi.fn()} canAdd={false} {...props} /></QueryClientProvider>);

describe('GroupStrip', () => {
  it('lists Server home, then the groups in order, with the selected one current', () => {
    strip({ selectedId: 'a|g1' });
    const nav = screen.getByRole('navigation', { name: 'Game groups' });
    const buttons = within(nav).getAllByRole('button');
    expect(buttons.map((b) => b.getAttribute('aria-label'))).toEqual(['Server home', 'Star Citizen', 'Helldivers 2']);
    expect(buttons.map((b) => b.getAttribute('title'))).toEqual(['Server home', 'Star Citizen', 'Helldivers 2']);
    expect(buttons.map((b) => b.getAttribute('aria-current'))).toEqual([null, 'true', null]);
    expect(buttons.some((b) => b.hasAttribute('aria-pressed'))).toBe(false);
  });

  it('clicking a group selects it', () => {
    const onSelect = vi.fn();
    strip({ onSelect });
    fireEvent.click(screen.getByRole('button', { name: 'Helldivers 2' }));
    expect(onSelect).toHaveBeenCalledWith('a|g2');
  });

  it('offers New game group only to those who can add one', () => {
    strip();
    expect(screen.queryByRole('button', { name: 'New game group' })).toBeNull();
    strip({ canAdd: true });
    expect(screen.getByRole('button', { name: 'New game group' })).toBeTruthy();
  });

  it('marks groups with mentions or unread messages', () => {
    strip({ channels: [channel('c2', 2, 1), channel('c3', 4)] });
    expect(screen.getByRole('button', { name: 'Star Citizen, mentioned' }).querySelector('.mu-group-dot')?.textContent).toBe('@');
    expect(screen.getByRole('button', { name: 'Helldivers 2, unread' }).querySelector('.mu-group-dot')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Helldivers 2, unread' }).getAttribute('title')).toBe('Helldivers 2');
    expect(screen.getByRole('button', { name: 'Server home' }).querySelector('.mu-group-dot')).toBeNull();
  });
});

describe('GroupPicker', () => {
  it('is a select of the groups that switches on change', () => {
    const onSelect = vi.fn();
    render(<GroupPicker groups={groups} channels={[]} selectedId="a|g1" onSelect={onSelect} />);
    const select = screen.getByRole('combobox', { name: 'Game group' }) as HTMLSelectElement;
    expect([...select.options].map((o) => o.textContent)).toEqual(['Server home', 'Star Citizen', 'Helldivers 2']);
    expect(select.value).toBe('a|g1');
    fireEvent.change(select, { target: { value: 'a|g2' } });
    expect(onSelect).toHaveBeenCalledWith('a|g2');
  });
});

describe('GroupPicker activity', () => {
  it('marks groups with mentions or unread in the option text', () => {
    render(<GroupPicker groups={groups} channels={[channel('c2', 2, 1), channel('c3', 4)]} selectedId={`${K}#community`} onSelect={vi.fn()} />);
    const select = screen.getByRole('combobox', { name: 'Game group' }) as HTMLSelectElement;
    expect([...select.options].map((o) => o.textContent)).toEqual(['Server home', 'Star Citizen (mentioned)', 'Helldivers 2 (unread)']);
  });
});

describe('groupActivity', () => {
  const g = group('a|g1', 'Star Citizen', ['c1', 'c2']);
  it('muted channels add no unread, but their mentions still count', () => {
    expect(groupActivity(g, [channel('c1', 5)], { c1: true })).toBeNull();
    expect(groupActivity(g, [channel('c1', 5, 2)], { c1: true })).toBe('mention');
  });
  it('a mention anywhere wins over unread', () => {
    expect(groupActivity(g, [channel('c1', 5), channel('c2', 1, 1)], {})).toBe('mention');
  });
  it('unread only is unread', () => {
    expect(groupActivity(g, [channel('c1', 5), channel('c2')], {})).toBe('unread');
    expect(groupActivity(g, [channel('c1'), channel('c9', 3, 3)], {})).toBeNull();
  });
});
