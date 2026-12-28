# Bugs and quirks of the original games

Faults of the original programs: those this project corrects, those it leaves as they are, and those only reported by
players. The code is translated as it is: a bug of a game is still there unless it is listed here as fixed. Faults of
this port are not listed here.

The reports come from players (Steam, GOG, the archived Café Tropico forum, mostly its
[list of tested bugs](https://web.archive.org/web/20090330025215/http://tropico.strategyplanet.gamespy.com:80/cafe/index.php?topic=9278.msg210428)).
How far each was followed is said with it:

- **Tested**: made to happen here with the game's own code, and seen gone with the fix.
- **From the code**: the cause was read in the program; it was not watched in play.
- **Reported**: known from players only; the cause was not looked for, or not found.

"Tropico" is Tropico 1.53 with Paradise Island, "Tropico 2" is Pirate Cove 1.2, both as GOG sells them.

## Overview

| # | Game | Fault | Known how | Fixed here? |
| --- | --- | --- | --- | --- |
| [1](#1-an-edicts-surcharge-is-paid-twice) | Tropico | The surcharge on edicts (a pompous president) is applied twice | tested | **fixed** |
| [2](#2-your-people-starve-counts-the-cattle) | Tropico | Animals and tourists count as people who starve | tested | **fixed** |
| [3](#3-hotel-rents-are-booked-twice) | Tropico | What a tourist pays for a room reaches the treasury twice | from the code | no: changes the balance |
| [4](#4-immigrant-and-homeless-are-swapped) | Tropico | Two conditions for scenarios have each other's name | from the code | no: scenarios may rely on it |
| [5](#5-build-crashes-in-the-scenario-taiwan) | Tropico | "Build" crashes in the scenario Taiwan | reported; tried, did not happen | no |
| [6](#6-the-folder-save-is-missing) | Tropico 2 | Saving crashes if the folder `Save` is missing | reported | **handled** |
| [7](#7-what-the-original-display-code-caused) | both | Faults of the old display code | reported | **do not apply**, mostly |
| [8](#8-a-number-key-leads-to-a-stranger) | Tropico | A number key leads to another person after the one it was set to has died | tested | **fixed** |
| [9](#9-ships-no-longer-dock-after-strikes) | Tropico | Ships no longer dock after strikes of the shipping lines | tested | **fixed** |
| [10](#10-upkeep-is-listed-as-wages) | Tropico | The yearbook lists the upkeep of many buildings under wages | tested | **fixed** |
| [11](#11-a-new-building-pays-more-than-is-allowed) | Tropico | A new building pays more than the World Bank allows | tested | **fixed** |
| [12](#12-the-demographics-lose-their-list) | Tropico 2 | With many captives the page of the demographics overflows | tested | **fixed** |
| [13](#13-loading-writes-old-news-into-the-log) | Tropico 2 | Each load repeats messages about buildings in the island's log | tested | **fixed** |
| [14](#14-the-anarchist-does-not-count-the-wealthy) | Tropico 2 | "The Anarchist" does not count wealthy captives, the island's log does | tested | no: as documented |

More that players report is under [Reported, not traced](#reported-not-traced).

## Bugs

### 1. An edict's surcharge is paid twice

Edicts can carry a surcharge, a percentage; players met it with a president who has the flaw "Pompous". The page of
the edicts shows the price with it. The function that passes an edict multiplies by it once for the amount, and once
more while taking the amount from the treasury. The edicts against a single person have functions of their own, which
are right; that is why players found "all but the individual edicts" too dear.

**Tested** by having the game pass edicts with the surcharge set by hand:

| Price | Surcharge | Shown | Paid before | Paid now |
| --- | --- | --- | --- | --- |
| $500 | none | $500 | $500 | $500 |
| $500 | 30 % | $650 | $845 | $650 |
| $3000 | 100 % | $6000 | $12000 | $6000 |

### 2. "Your people starve" counts the cattle

Whoever wants to eat and finds nothing is counted in the statistic "meals skipped", which the warning goes by.
Cows, goats and tourists go through the same function. Right after counting, the game asks whether it is a person
before letting it complain of hunger; the count now asks the same. (A developer answered players in 2002 that animals
were left out. In this version they are not.)

**Tested** by giving one unit every kind in turn and nothing to eat: before, each of the 52 kinds was counted; now
only those the game itself takes for persons. The warning itself was not waited for.

### 3. Hotel rents are booked twice

When a tourist pays for the room, the rent is booked as "hotel rents" and then once more, in full, under a second
heading. Both bookings go through the function that adds to the treasury, so the money arrives twice. Rents of the
islanders are booked once. **From the code.**

It is left as it is: without it hotels earn half, and the scenarios of Paradise Island were made and balanced with it.

### 4. "Immigrant" and "homeless" are swapped

The conditions `UnitIsImmigrant` and `UnitIsHomeless` of the scenario language each give the other's answer. **From
the code.** None of the maps that come with the game uses them. Scenarios made by players may allow for it, so it is
left.

### 5. "Build" crashes in the scenario Taiwan

Players report that from about 1972, after the offer of free tourist buildings, a click on "Build" ends the game, also
after loading. The offer adds two free buildings to a counter. With a copy of the map that makes the gift at once, the
build menu opened, all its pages could be turned, tourist buildings cost nothing and could be selected. **It did not
crash**; the gift alone is not the cause. A saved game from just before it would help.

### 6. The folder `Save` is missing

An early GOG installation came without the folder, and saving crashed. This project creates the folders of a file
the game writes. That is how its file functions work; the case was not played.

### 7. What the original display code caused

The program does not use Windows' DirectDraw, Direct3D or display modes; they are implemented here. These reports
concern them and were not reproduced: a garbled picture or a crash with the hardware renderer (both games), error
#150 with several monitors (Tropico), a crash on loading a map since Windows XP, and the start error about 640x480 or
16-bit colour (Tropico 2). Menus without text after Alt+Tab (Tropico 2) were not tried. The low frame rate of
Tropico 2 has causes in the game too (it draws up to 20,000 times a frame when zoomed out); what was done about it is
in [notes/tropico2.md](notes/tropico2.md).

### 8. A number key leads to a stranger

Ctrl and a number key remember who or what is chosen, and the key alone leads back there. The game remembers a
person or a building by its place in a list only. Once the person has died, the place is given to the next who
comes, and the key leads to them. Now a key forgets a person or a building that is gone, and does nothing until it is
set again.

**Tested** by having the game set two keys to two people, remove the first and fill the place again: before, the first
key chose the newcomer; now it chooses nobody, and the second still works. Buildings go the same way in the code; that
was not tried.

### 9. Ships no longer dock after strikes

Four ships can wait for a dock. Each has a place, which the dock keeps as the ship's number and which the ship gives back
when it goes in. If the shipping lines go on strike while it waits, it leaves and keeps the place. Nothing else gives it back, so
every such ship costs the dock a place for good; once all four are gone, no ship comes any more. Now a place is
free again if the ship that has it is gone, or no longer bound for that dock. The game looks this up whenever a ship seeks a
dock, so a saved game with a blocked dock recovers by itself.

**Tested** in play, with time sped up: a strike begun while a ship waited left its place taken after the ship had
gone; now it is free for the next. With all four places of the dock set to a ship that had gone, three ships came in the next
250,000 minutes of the game (half a year) and none docked; now the first of them did. Four strikes in a row were not played.

### 10. Upkeep is listed as wages

The yearbook has two lines each, wages and upkeep, for churches, hospitals, schools and banks, and for docks, airports,
power plants and the like. The upkeep of both groups was booked under the wages, and the two lines for upkeep stayed
empty. All sums were right and still are. Years already in a saved game stay as they were booked.

**Tested** by having the game book the upkeep of buildings of both groups, before and after. The page of the yearbook was not
looked at.

### 11. A new building pays more than is allowed

When the World Bank limits pay ($20, $15, $10, $5 or $1 a month, by the debts), the pay in all buildings is lowered, and the
page of a building offers no more. But a new building of a kind the island does not have yet starts with the usual pay
of its kind, up to $20. It now starts within the limit. The limit of a stingy president ($25) is kept to in the same way;
no kind starts above it.

**Tested** by having the game make buildings with a limit set by hand: at $15 and $10 they paid $20, now $15 and $10. This may be
what players mean by bankers whose pay ignores the limit; banks in particular were not tried.

### 12. The demographics lose their list

The page shows craftsmen, labourers and wealthy captives, and below them a list of traits to look at them by. Each
group may take a third of the page, and its title is not counted. With three large groups the last one runs over the
end of the page and the list is gone. Now the large groups stand closer together when the list would get too little.

**Tested** with 69 craftsmen, 480 labourers and 116 wealthy captives, at 1080p and 1440p: before, no list and a row cut
off; now the list is there and can be scrolled. With 322 captives, where the page was right, the picture is the same as
before.

### 13. Loading writes old news into the log

The first building of a kind is worth entries in the island's log: what can be made, built or decreed now. Loading a
game reads the log and then adds the buildings one by one through the same function, so each load wrote these entries
once more, with the day of the save. Buildings that are loaded no longer do. Entries that are already in a saved game
stay.

**Tested** by saving and loading: before, two entries more; now none. That a newly finished building still gets its
entry was read in the code, not watched.

### 14. "The Anarchist" does not count the wealthy

The scenario asks for 150 captives (200 for silver, 250 for gold) and counts with `num_captives`, which the game's
documentation of the scenario language defines as captive workers. The number at the bottom of the screen leaves the
wealthy out as well; only the island's log adds them. **Tested**: about 242 workers and 50 wealthy captives win silver,
not gold. It is left as it is: go by the number at the bottom of the screen.

## Addresses

| # | Program | Where | What |
| --- | --- | --- | --- |
| 1 | Tropico | `0x0043db10` | An edict is passed; the surcharge at `0x0043dc46`, again at `0x0043dc5d` |
| 1 | Tropico | `0x0043cc40` | The price shown |
| 1 | Tropico | `0x0043dc68` | The fix: the price without surcharge, before the second multiplication |
| 2 | Tropico | `0x004aa130` | A unit eats; a skipped meal is counted at `0x004aa313`, where the fix is |
| 2 | Tropico | `0x004c6110` | Whether a kind of unit is a person |
| 3 | Tropico | `0x004acc40` | Rent is paid; booked at `0x004ad320` and `0x004ad340` |
| 3 | Tropico | `0x0048b580` | Adds to the treasury and to a statistic |
| 4 | Tropico | `0x00442ccc`, `0x00442cea` | The answers: no home; the immigrant's mark |
| 5 | Tropico | `0x0040fb40`, `0x00426450` | A building is made (a free one is used up); its price |
| 8 | Tropico | `0x0046ac60`, `0x0046ad10` | A number key is set; it is used. The keys are at `0x005f1538` |
| 8 | Tropico | `0x004f3880` | A place in a list becomes free, where the fix is |
| 9 | Tropico | `0x004baac0` | A waiting ship: on a strike it leaves, else `0x0041a5c0` gives its place back |
| 9 | Tropico | `0x0041a6d0` | Whether a dock has a place left, where the fix is |
| 10 | Tropico | `0x00415b74`, `0x004acd59` | The heading for the upkeep and for the wages, by the kind of building |
| 10 | Tropico | `0x00415bc5` | The upkeep is booked, where the fix is |
| 11 | Tropico | `0x0045d000` | The World Bank's limit, kept at `0x005f0c4d` |
| 11 | Tropico | `0x00410ae8`, `0x004115ff`, `0x0041819d` | A building has its first pay, where the fix is |
| 12 | Tropico 2 | `0x005c2f90`, `0x005c380c` | The page is laid out; there, the most room for a group, where the fix is |
| 13 | Tropico 2 | `0x00886390`, `0x00887850` | A building is added; the entries for the first of its kind |
| 13 | Tropico 2 | `0x0045e747` | A building of a saved game is added, where the fix is |
| 14 | Tropico 2 | `0x0058939a` | The number of captives for scenarios |

The fixes are in `bugs.rs` of each game, in `app/src/patches/tropico1` and `tropico2`.

## Reported, not traced

Nothing here was looked for in the program, unless it says so. Most need a saved game in which it happens.

**Tropico**

- Crashes: random ones in long games, during a rebel attack or a coup, near 2000 citizens, when a ship docks after a
  building that had requested workers was removed.
- Factories ignore delivered raw materials; wood is lost when a lumber mill supplies a furniture factory and the dock.
- Builders do not build for years.
- The population shrinks above about 1450 although more are born than die (perhaps intended).
- Soldiers stay in alarm and starve; teachers quit at once whatever they are paid.
- The yearbook loses its history after the editor was used.
- The Spanish, French and Italian GOG releases lack 13 of the 45 maps that the English and German ones have.

**Tropico 2**

- A crash after a won mission (the victory animation). Tried with a scenario (the whole film, then both buttons) and
  the first episode of the campaign (film skipped): it did not happen.
- Carriers do not fetch goods, for example from the mine to the smithy.
- The second ship is not recognised in the fifth mission of the campaign.
- The same strength can be chosen twice. Looked at: the page is a list with a box to tick for each strength, and the
  two are read from different lines of it; no way to choose one twice was found in this version.
- Games saved while paused were broken; the game's patch 1.2 corrected that.
