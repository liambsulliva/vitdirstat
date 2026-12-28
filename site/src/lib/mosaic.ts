type CategoryId =
  "games" | "apps" | "media" | "saves" | "system" | "cruft" | "other";

interface Block {
  x: number;
  y: number;
  w: number;
  h: number;
  type: CategoryId;
  opacity: number;
}

export const mosaicSize = { w: 1584, h: 1320 };
const gap = 4;
const regions: CategoryId[] = [
  "games",
  "apps",
  "media",
  "games",
  "saves",
  "cruft",
  "apps",
  "system",
  "games",
  "other",
  "media",
  "apps",
];

const randomFrom = (seed: number) => () => {
  seed = (seed * 16807) % 2147483647;
  return seed / 2147483647;
};

/** Splits the page background into WinDirStat's uneven blocks, one type to a region. */
export const makeMosaic = (seed = 20): Block[] => {
  const random = randomFrom(seed);
  let region = 0;
  const split = (
    x: number,
    y: number,
    w: number,
    h: number,
    type?: CategoryId,
  ): Block[] => {
    const next =
      type ??
      (w * h < 230_000 ? regions[region++ % regions.length] : undefined);
    const isSmall = w * h < 9_000 + random() * 26_000;
    if ((next && isSmall) || Math.max(w, h) < 90)
      return [
        {
          x,
          y,
          w: w - gap,
          h: h - gap,
          type: next ?? "other",
          opacity: 0.2 + Math.round(random() * 4) * 0.06,
        },
      ];
    const share = 0.34 + random() * 0.32;
    if (w > h * 0.95) {
      const cut = Math.round(w * share);
      return [
        ...split(x, y, cut, h, next),
        ...split(x + cut, y, w - cut, h, next),
      ];
    }
    const cut = Math.round(h * share);
    return [
      ...split(x, y, w, cut, next),
      ...split(x, y + cut, w, h - cut, next),
    ];
  };
  return split(0, 0, mosaicSize.w, mosaicSize.h);
};
