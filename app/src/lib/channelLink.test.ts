import { describe, expect, it } from 'vitest';
import { channelFromLocation, channelLink } from './channelLink';

describe('channel links', () => {
  it('a live channel links to its own server', () => {
    expect(channelLink('https://a.example|c1', 'https://web.example')).toBe('https://a.example/channel/c1');
  });

  it('a channel without a server links to the page it was copied on', () => {
    expect(channelLink('vgc-general', 'https://web.example')).toBe('https://web.example/channel/vgc-general');
  });

  it('opening a link names the channel on the server that served the app', () => {
    expect(channelFromLocation('/channel/c1', 'https://a.example')).toBe('https://a.example|c1');
    expect(channelFromLocation('/channel/c1/', 'https://a.example')).toBe('https://a.example|c1');
  });

  it('other pages are not channel links', () => {
    expect(channelFromLocation('/invite/abcd', 'https://a.example')).toBeNull();
    expect(channelFromLocation('/channel/', 'https://a.example')).toBeNull();
    expect(channelFromLocation('/channel/a/b', 'https://a.example')).toBeNull();
  });
});
