'use strict';

function pageNames(pages) {
  const names = pages.map(page => page.shortName);
  const groups = new Map();
  for (const [i, name] of names.entries()) {
    if (!groups.has(name)) groups.set(name, []);
    groups.get(name).push(i);
  }
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    const titles = group.map(i => pages[i].title);
    const words = titles.map(title => [...title.matchAll(/[\p{L}\p{M}\p{N}]+|[^\s]/gu)]);
    const first = words[0];
    let prefix = 0;
    while (prefix < first.length && words.every(parts => parts[prefix]?.[0] === first[prefix][0])) prefix++;
    let suffix = 0;
    while (suffix < first.length && words.every(parts => parts.at(-suffix - 1)?.[0] === first.at(-suffix - 1)[0])) suffix++;
    for (const [i, parts] of words.entries()) {
      const end = parts.length - suffix;
      const title = titles[i];
      names[group[i]] = prefix < end
        ? title.slice(parts[prefix].index, parts[end - 1].index + parts[end - 1][0].length)
        : title;
    }
  }
  return names;
}
