import { createDemoApi } from './demo';
import type { Api, Candidate, ServiceId } from './types';

/** A failed request. The message carries the status only, never a body, so no secret leaks. */
export class ApiError extends Error {
  readonly status: number;
  constructor(status: number) {
    super(`Request failed (${status})`);
    this.name = 'ApiError';
    this.status = status;
  }
}

type FetchFn = (input: string, init?: RequestInit) => Promise<Response>;

export function createHttpApi(
  fetchFn: FetchFn = (input, init) => globalThis.fetch(input, init),
  base = '',
): Api {
  async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const response = await fetchFn(`${base}/api${path}`, {
      method,
      credentials: 'same-origin',
      headers: {
        Accept: 'application/json',
        ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!response.ok) throw new ApiError(response.status);
    if (response.status === 204) return undefined as T;
    const text = await response.text();
    return (text ? JSON.parse(text) : undefined) as T;
  }
  const seg = encodeURIComponent;

  return {
    accounts: () => request('GET', '/accounts'),
    saveSession: (service, secret) => request('PUT', `/accounts/${seg(service)}/session`, { secret }),
    refreshSession: (service) => request('POST', `/accounts/${seg(service)}/refresh`),
    home: () => request('GET', '/home'),
    startRadio: (trackId, playlist) => request('POST', '/radio', { trackId, playlist }),
    reviewList: () => request('GET', '/matches/review'),
    searchMatches: (query, service) =>
      request('GET', `/matches/search?q=${seg(query)}&service=${seg(service)}`),
    saveMatch: (itemId, candidate: Candidate) =>
      request('PUT', `/matches/${seg(itemId)}`, {
        candidateId: candidate.id,
        source: candidate.source,
      }),
    libraryStatus: () => request('GET', '/library/status'),
    runUpdate: (service: ServiceId) => request('POST', `/library/update/${seg(service)}`),
    backup: () => request('POST', '/library/backup'),
  };
}

/** Demo mode: `?demo` in the address, or VITE_MOBILE_DEMO=1 at build time. */
export function isDemo(search: string, env: string | undefined): boolean {
  return env === '1' || new URLSearchParams(search).has('demo');
}

export function getApi(): Api {
  return isDemo(globalThis.location?.search ?? '', import.meta.env.VITE_MOBILE_DEMO)
    ? createDemoApi()
    : createHttpApi();
}
