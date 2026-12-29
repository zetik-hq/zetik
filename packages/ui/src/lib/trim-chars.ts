/**
 * Removes every trailing character of `value` that is listed in `chars`.
 *
 * Reads each character at most once. A regex such as `/\/+$/` restarts at every
 * slash, so its time grows with the square of a long run in the middle of the input.
 */
export function trimEndChars(value: string, chars: string): string {
  let end = value.length;
  while (end > 0 && chars.includes(value.charAt(end - 1))) {
    end -= 1;
  }
  return value.slice(0, end);
}

/** Removes every leading and trailing character of `value` that is listed in `chars`. */
export function trimChars(value: string, chars: string): string {
  const trimmed = trimEndChars(value, chars);
  let start = 0;
  while (start < trimmed.length && chars.includes(trimmed.charAt(start))) {
    start += 1;
  }
  return trimmed.slice(start);
}
