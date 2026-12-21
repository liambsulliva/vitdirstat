# VitDirStat 1.1.0 scan timings

The release build scanned `ux0:` in **70,145 ms**, 65.9% less time than the original 205,530 ms. The finished map appeared after 70,335 ms. The target was 51,382 ms.

Each run listed every folder on the same Vita. The baseline had 161,908 nodes and one unreadable folder. The new runs had 161,910 nodes, 7,103 folders, 154,806 files and no unreadable folders. All three files of 2 GiB or more kept their full sizes. The card held about 97.3 GB. These were full rescans without a reboot or a forced filesystem cache flush.

## Scan and follow-up work

All times are in milliseconds. Scan measures elapsed time through sorting. I/O, classification, lock waits and tree updates sum the workers' time, so they overlap. The early builds rounded each folder's timing down to whole milliseconds. The new builds round after summing. Owner lookup and saving the cache follow the scan.

| Build | Scan | I/O | Classify | Lock | Apply | Sort | Owners | Save |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Original | 205,530 |  |  |  |  |  | 3,639 | 2,809 |
| Round 1 | 117,745 | 94,682 | 7,608 | 14,101 | 516 | 497 | 1,905 | 2,442 |
| Round 2, four readers | 90,805 | 348,565 | 5,473 | 1,082 | 396 | 510 | 1,879 | 975 |
| One reader at 444 MHz | 77,760 | 73,882 | 2,826 | 57 | 453 | 386 | 1,870 | 903 |
| Two readers at 444 MHz | 68,772 | 133,018 | 2,936 | 153 | 489 | 388 | 1,897 | 5,197 |
| Four readers at 444 MHz | 70,484 | 276,287 | 2,926 | 281 | 530 | 387 | 1,864 | 5,562 |
| Three readers, forward order | 68,559 | 202,249 | 1,467 | 44 | 509 | 390 | 1,752 | 1,242 |
| Three readers, fixed cores | 68,416 | 201,458 | 1,483 | 343 | 505 | 385 | 1,983 | 1,042 |
| Two readers, timed directory calls | 68,499 | 133,997 | 1,452 | 123 | 444 | 385 | 1,841 | 781 |
| Release, two readers | 70,145 | 137,051 | 1,423 | 117 | 431 | 383 | 2,045 | 971 |

The fastest trial took 68,416 ms with three readers on separate cores. Two readers with normal scheduling took 68,538 ms in the same build. The release uses two readers. The CPU ran at 444 MHz during the scan and returned to 333 MHz. The bus was already at 222 MHz.

## Directory access

Build with `--features scan-profile` to record the calls separately. The table shows microseconds summed across workers. Each run made 169,011 calls to `sceIoDread`, including one end-of-directory check per folder.

| Readers | Open | Read | Close | Names and entries | Dates |
| --- | ---: | ---: | ---: | ---: | ---: |
| One | 23,731,585 | 48,031,315 | 1,137,064 | 660,506 | 305,160 |
| One, fixed core | 23,816,202 | 47,203,274 | 1,079,634 | 675,062 | 308,983 |
| Two | 29,030,532 | 100,984,495 | 2,956,435 | 711,265 | 297,819 |
| Three | 35,020,455 | 158,972,822 | 7,117,269 | 727,165 | 299,760 |

With two readers, at least one was inside `read_dir` for 68,006 of 68,499 ms. With three, that figure was 68,113 of 68,556 ms. Each overlapping interval counts once. This puts the observed limit near 68 seconds for this card and the [VitaSDK directory API](https://docs.vitasdk.org/group__SceDirEntUser.html). These measurements include waits and entry conversion. They cannot establish a universal hardware limit.

The release loaded the saved tree in 1,750 ms, down from 2,760 ms. Opening a saved tree does not verify the current contents of the card. A full rescan still reads each entry because a file can change without changing its parent folder's timestamp.

The final frame took 149 ms of work on the release build. The preceding two-reader build logged 628 ms for that frame. The app now shares the finished tree with background readers and lets the UI run between batches of sorted folders.
