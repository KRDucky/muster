import { describe, expect, it } from 'vitest';
import type { Channel, GameGroup } from '@/types/models';
import { groupOfChannel, selectedGroup } from './groups';

const group = (id: string) => ({ id, communityId: 'a|k1', name: id, game: null }) as unknown as GameGroup;

describe('groupOfChannel', () => {
  it('is the channel group, or the community-wide group when it has none', () => {
    expect(groupOfChannel({ groupId: 'a|g1', communityId: 'a|k1' } as Channel)).toBe('a|g1');
    expect(groupOfChannel({ groupId: null, communityId: 'a|k1' } as unknown as Channel)).toBe('a|k1#community');
  });
});

describe('selectedGroup', () => {
  const groups = [group('a|k1#community'), group('a|g1'), group('a|g2')];
  it('is the remembered group while it exists', () => {
    expect(selectedGroup(groups, 'a|g2')?.id).toBe('a|g2');
  });
  it('falls back to the first group when the remembered one is gone or unset', () => {
    expect(selectedGroup(groups, 'a|g9')?.id).toBe('a|k1#community');
    expect(selectedGroup(groups, undefined)?.id).toBe('a|k1#community');
  });
  it('is undefined without groups', () => {
    expect(selectedGroup([], 'a|g1')).toBeUndefined();
  });
});
