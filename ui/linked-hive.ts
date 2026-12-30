// The hive a link named, as the pages on the way to the Hives page pass it
// on. A link that opens Forager at a hive lands on the Hives page with the
// hive in the page's own address, `?hive=<its address>` — through Welcome
// and the consent statement first when they are still to come, and named
// after them, so the person the link brought still lands on that hive.

/// The hive the link named, read from a page address's query, or null when
/// no link named one.
export const linkedHive = (search: string): string | null => {
  const hive = new URLSearchParams(search).get("hive");
  return hive === "" ? null : hive;
};

/// `page`, with the hive the link named still in its query, so that the
/// page the address names can pass it on too.
export const carryingHive = (page: string, hive: string | null): string =>
  hive === null ? page : `${page}?hive=${encodeURIComponent(hive)}`;
