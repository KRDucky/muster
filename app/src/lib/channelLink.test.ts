import { describe, expect, it } from 'vitest';
import { channelFromLocation, channelLink, postFromLocation, postLink } from './channelLink';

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

  it('a forum post links to its channel and post on its own server', () => {
    expect(postLink('https://a.example|f1', 'https://a.example|p3', 'https://web.example')).toBe('https://a.example/channel/f1/post/p3');
  });

  it('opening a post link names the channel and the post', () => {
    expect(postFromLocation('/channel/f1/post/p3', 'https://a.example')).toEqual({ channelId: 'https://a.example|f1', postId: 'https://a.example|p3' });
    expect(postFromLocation(new URL(postLink('https://a.example|f%1', 'https://a.example|p 3', '')).pathname, 'https://a.example'))
      .toEqual({ channelId: 'https://a.example|f%1', postId: 'https://a.example|p 3' });
  });

  it('a channel link is not a post link', () => {
    expect(postFromLocation('/channel/f1', 'https://a.example')).toBeNull();
    expect(postFromLocation('/channel/f1/post/', 'https://a.example')).toBeNull();
  });
  it('ignores a link that is not valid URL encoding', () => {
    expect(postFromLocation('/channel/f1/post/%ZZ', 'https://a.example')).toBeNull();
    expect(channelFromLocation('/channel/%ZZ', 'https://a.example')).toBeNull();
  });
});
