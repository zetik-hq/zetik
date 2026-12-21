/** Returns whether the active Starlight entry or pathname represents a 404 page. */
export function isNotFoundRoute(entryId: string, pathname: string): boolean {
  return (
    entryId === "404" ||
    entryId.endsWith("/404") ||
    /^\/(?:fr\/)?404(?:\.html|\/)?$/.test(pathname)
  );
}

/** Converts a docs pathname (EN or FR) to its English equivalent. */
export function toEnPath(current: string, isNotFound: boolean): string {
  if (isNotFound || current === "/fr" || current === "/fr/") {
    return "/";
  }
  return current.replace(/^\/fr\//, "/");
}

/** Converts a docs pathname (EN or FR) to its French equivalent with trailing slash. */
export function toFrPath(current: string, isNotFound: boolean): string {
  if (isNotFound) {
    return "/fr/";
  }
  if (current === "/fr" || current.startsWith("/fr/")) {
    return current.endsWith("/") ? current : `${current}/`;
  }
  const normalized = current.startsWith("/") ? current : `/${current}`;
  return normalized === "/" ? "/fr/" : `/fr${normalized}`;
}
