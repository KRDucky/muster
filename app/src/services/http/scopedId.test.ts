import { describe, expect, it } from 'vitest';
import { originOf, sameServer, tag, tagOrNull, untag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example:8443';

describe('server-tagged ids', () => {
  it('round-trips an id through its server', () => {
    expect(untag(tag(A, '01J'))).toEqual({ origin: A, id: '01J' });
    expect(tag(B, 'x')).toBe('https://b.example:8443|x');
    expect(untag(tag(B, 'x'))).toEqual({ origin: B, id: 'x' });
  });

  it('keeps null as null', () => {
    expect(tagOrNull(A, null)).toBeNull();
    expect(tagOrNull(A, 'y')).toBe(tag(A, 'y'));
  });

  it('refuses ids that do not name a server', () => {
    for (const bad of ['plain', 'https://a.example/path|x', '|x', `${A}|`, 'a.example|x']) {
      expect(() => untag(bad), bad).toThrow(expect.objectContaining({ code: 'invalid_id' }));
    }
  });

  it('reads the server of tagged ids only', () => {
    expect(originOf(tag(A, '1'))).toBe(A);
    expect(originOf('plain')).toBeUndefined();
    expect(originOf(undefined)).toBeUndefined();
    expect(originOf(null)).toBeUndefined();
  });

  it('refuses ids from different servers in one call', () => {
    expect(sameServer(tag(A, '1'), tag(A, '2'))).toBe(A);
    expect(() => sameServer(tag(A, '1'), tag(B, '2'))).toThrow(expect.objectContaining({ code: 'invalid_id' }));
  });
});
