import { describe, expect, it } from 'vitest';
import { createFiles, toAttachment } from './files';
import { fakeApi, page } from './fakeApi.testutil';
import { tag } from './scopedId';
import { ApiError } from './client';

const A = 'https://a.example';
const B = 'https://b.example';
const wireFile = (id: string, extra: object = {}) => ({ id, name: `${id}.png`, sizeBytes: 10, kind: 'image', url: `/api/v1/files/${id}`, ...extra });
const wireEmote = (id: string, name: string) => ({ id, communityId: 'k1', name, url: `/api/v1/emotes/${id}`, animated: false, createdAt: '2026-12-11T10:00:00Z' });

describe('live files', () => {
  it('sets, fetches and removes community and group icons on their own server', async () => {
    const blob = new Blob(['x']);
    const { api, calls } = fakeApi({ [A]: { 'PUT /communities/k1/icon': { iconId: 'i1' }, 'PUT /communities/k1/groups/g1/icon': { iconId: 'i2' }, 'DELETE /communities/k1/icon': null, 'DELETE /communities/k1/groups/g1/icon': null, 'GET /icons/i1': blob } });
    const files = createFiles(api);
    const image = new File([new Uint8Array([1])], 'crest.png', { type: 'image/png' });
    expect(await files.setIcon({ communityId: tag(A, 'k1') }, image)).toBe(tag(A, 'i1'));
    expect(calls[0]?.settings).toMatchObject({ method: 'PUT', raw: image });
    expect(await files.setIcon({ communityId: tag(A, 'k1'), groupId: tag(A, 'g1') }, image)).toBe(tag(A, 'i2'));
    await files.removeIcon({ communityId: tag(A, 'k1') });
    await files.removeIcon({ communityId: tag(A, 'k1'), groupId: tag(A, 'g1') });
    expect(calls.map((c) => c.settings.method ?? 'GET')).toEqual(['PUT', 'PUT', 'DELETE', 'DELETE']);
    expect(await files.iconImage(tag(A, 'i1'))).toBe(blob);
    expect(calls[4]?.settings.as).toBe('blob');
  });

  it("removes a group's icon at the group's own path", async () => {
    const { api, calls } = fakeApi({ [A]: { 'DELETE /communities/k1/groups/g1/icon': null } });
    await createFiles(api).removeIcon({ communityId: tag(A, 'k1'), groupId: tag(A, 'g1') });
    expect(calls).toHaveLength(1);
    expect(calls[0]).toMatchObject({ origin: A, method: 'DELETE', path: '/communities/k1/groups/g1/icon' });
  });

  it('passes a 403 on icon upload on and asks nothing more', async () => {
    const refused = new ApiError('forbidden', 'You may not change this icon', 403);
    const { api, calls } = fakeApi({ [A]: { 'PUT /communities/k1/icon': refused } });
    const image = new File([new Uint8Array([1])], 'crest.png', { type: 'image/png' });
    await expect(createFiles(api).setIcon({ communityId: tag(A, 'k1') }, image)).rejects.toBe(refused);
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual(['PUT /communities/k1/icon']);
  });

  it('uploads the raw file to its channel by display name and tags the answer', async () => {
    const { api, calls } = fakeApi({ [B]: { 'POST /channels/c1/files': wireFile('f1') } });
    const file = new File([new Uint8Array([1])], 'hangar shot.png', { type: 'image/png' });
    const a = await createFiles(api).upload(tag(B, 'c1'), file);
    expect(a.id).toBe(tag(B, 'f1'));
    expect(calls[0]?.settings.raw).toBe(file);
    expect(calls[0]?.settings.query?.get('name')).toBe('hangar shot.png');
  });

  it('shows an attachment of a kind this client does not know as a plain file', () => {
    expect(toAttachment(A, wireFile('f1', { kind: 'audio' }))).toMatchObject({ id: tag(A, 'f1'), kind: 'file' });
    expect(() => toAttachment(A, wireFile('f1', { kind: 7 }))).toThrow();
  });

  it('downloads a file from the server it belongs to, as a Blob', async () => {
    const blob = new Blob(['x']);
    const { api, calls } = fakeApi({ [A]: {}, [B]: { 'GET /files/f1': blob } });
    expect(await createFiles(api).download(tag(B, 'f1'))).toBe(blob);
    expect(calls[0]).toMatchObject({ origin: B, settings: { as: 'blob' } });
  });

  it('lists a media gallery by kind across pages', async () => {
    const item = (id: string) => ({ ...wireFile(id), messageId: `m-${id}`, authorId: 'u1', createdAt: '2026-12-11T10:00:00Z' });
    let n = 0;
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/media': () => (n++ === 0 ? { items: [item('f1')], nextCursor: 'p2' } : page([item('f2')])) } });
    const items = await createFiles(api).listMedia(tag(A, 'c1'), 'video');
    expect(items.map((i) => [i.id, i.messageId, i.authorId])).toEqual([[tag(A, 'f1'), tag(A, 'm-f1'), tag(A, 'u1')], [tag(A, 'f2'), tag(A, 'm-f2'), tag(A, 'u1')]]);
    expect(calls[0]?.settings.query?.get('kind')).toBe('video');
    expect(calls[1]?.settings.query?.get('cursor')).toBe('p2');
  });

  it('reads a community storage budget', async () => {
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/storage': { usedBytes: 5, quotaBytes: 100, maxUploadBytes: 50 } } });
    expect(await createFiles(api).storage(tag(A, 'k1'))).toEqual({ usedBytes: 5, quotaBytes: 100, maxUploadBytes: 50 });
  });
});

describe('live emotes', () => {
  it('lists, adds, renames and deletes emotes on the community server', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /communities/k1/emotes': [wireEmote('e1', 'o7')],
      'POST /communities/k1/emotes': wireEmote('e2', 'gg'),
      'PATCH /emotes/e2': wireEmote('e2', 'good_game'),
      'DELETE /emotes/e2': undefined,
      'GET /emotes/e1': new Blob(['png']),
    } });
    const files = createFiles(api);
    expect(await files.listEmotes(tag(A, 'k1'))).toEqual([{ id: tag(A, 'e1'), communityId: tag(A, 'k1'), name: 'o7', animated: false }]);
    const image = new File([new Uint8Array([1])], 'gg.png');
    expect((await files.addEmote(tag(A, 'k1'), 'gg', image)).id).toBe(tag(A, 'e2'));
    expect(calls[1]?.settings).toMatchObject({ method: 'POST', raw: image });
    expect(calls[1]?.settings.query?.get('name')).toBe('gg');
    expect((await files.renameEmote(tag(A, 'e2'), 'good_game')).name).toBe('good_game');
    expect(calls[2]?.body).toEqual({ name: 'good_game' });
    await files.deleteEmote(tag(A, 'e2'));
    expect(calls[3]).toMatchObject({ method: 'DELETE', path: '/emotes/e2' });
    expect(await files.emoteImage(tag(A, 'e1'))).toBeInstanceOf(Blob);
    expect(calls[4]?.settings.as).toBe('blob');
  });

  it('accepts an emote list wrapped in items', async () => {
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/emotes': { items: [wireEmote('e1', 'o7')] } } });
    expect((await createFiles(api).listEmotes(tag(A, 'k1'))).map((e) => e.name)).toEqual(['o7']);
  });
});

describe('files on the desktop', () => {
  it('says they work in the web client for now', async () => {
    const { api } = fakeApi({ [A]: {} });
    await expect(createFiles(api, { binary: false }).download(tag(A, 'f1'))).rejects.toMatchObject({ code: 'not_available', message: expect.stringContaining('web client') });
  });
});
