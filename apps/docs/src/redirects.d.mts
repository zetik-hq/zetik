export type RedirectTarget =
  | string
  | {
      status: 300 | 301 | 302 | 303 | 304 | 307 | 308;
      destination: string;
    };

export const redirects: Record<string, RedirectTarget>;
