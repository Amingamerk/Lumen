import { describe, expect, it, vi } from 'vitest';
import { ApiError, createHttpApi, isDemo } from './api';
import { createDemoApi } from './demo';

type FetchFn = (input: string, init?: RequestInit) => Promise<Response>;

function reply(body: unknown, status = 200) {
  return vi.fn<FetchFn>(async () => new Response(body === undefined ? null : JSON.stringify(body), { status }));
}

describe('createHttpApi', () => {
  it('reads accounts from /api/accounts', async () => {
    const fetchFn = reply([{ service: 'youtube', status: 'active', detail: 'ok' }]);
    const api = createHttpApi(fetchFn);
    expect(await api.accounts()).toHaveLength(1);
    expect(fetchFn).toHaveBeenCalledWith('/api/accounts', expect.objectContaining({ method: 'GET' }));
  });

  it('sends a secret in the body, never in the address', async () => {
    const fetchFn = reply(undefined, 204);
    await createHttpApi(fetchFn).saveSession('spotify', 'sp-secret');
    const [url, init] = fetchFn.mock.calls[0] ?? ['', {}];
    expect(url).toBe('/api/accounts/spotify/session');
    expect(url).not.toContain('sp-secret');
    expect(init?.method).toBe('PUT');
    expect(JSON.parse(init?.body as string)).toEqual({ secret: 'sp-secret' });
  });

  it('starts radio with the track and playlist name', async () => {
    const fetchFn = reply({ playlist: 'Lumen Radio', added: 25 });
    const result = await createHttpApi(fetchFn).startRadio('t1', 'Lumen Radio');
    expect(result.added).toBe(25);
    const init = fetchFn.mock.calls[0]?.[1];
    expect(JSON.parse(init?.body as string)).toEqual({ trackId: 't1', playlist: 'Lumen Radio' });
  });

  it('encodes search queries', async () => {
    const fetchFn = reply([]);
    await createHttpApi(fetchFn).searchMatches('a&b c', 'soundcloud');
    expect(fetchFn.mock.calls[0]?.[0]).toBe('/api/matches/search?q=a%26b%20c&service=soundcloud');
  });

  it('throws an ApiError that carries the status and not the body', async () => {
    const fetchFn = vi.fn<FetchFn>(async () => new Response('cookie=leak', { status: 401 }));
    const error = await createHttpApi(fetchFn)
      .saveSession('youtube', 'x')
      .catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).status).toBe(401);
    expect((error as ApiError).message).not.toContain('leak');
  });

  it('posts library updates and backups', async () => {
    const fetchFn = reply(undefined, 204);
    await createHttpApi(fetchFn).runUpdate('youtube');
    expect(fetchFn.mock.calls[0]?.[0]).toBe('/api/library/update/youtube');
    expect(fetchFn.mock.calls[0]?.[1]).toEqual(expect.objectContaining({ method: 'POST' }));
  });
});

describe('isDemo', () => {
  it('turns on with ?demo or the env flag', () => {
    expect(isDemo('?demo', undefined)).toBe(true);
    expect(isDemo('', '1')).toBe(true);
    expect(isDemo('?x=1', undefined)).toBe(false);
    expect(isDemo('', '0')).toBe(false);
  });
});

describe('createDemoApi', () => {
  it('serves the three Home rows and drops a reviewed track', async () => {
    const api = createDemoApi(0);
    expect((await api.home()).map((row) => row.title)).toEqual([
      'Because you played Midnight City',
      'More from artists you like',
      'Rediscover',
    ]);
    const [first] = await api.reviewList();
    const [candidate] = await api.searchMatches('x', 'youtube');
    await api.saveMatch(first.id, candidate);
    expect((await api.reviewList()).some((item) => item.id === first.id)).toBe(false);
  });
});
