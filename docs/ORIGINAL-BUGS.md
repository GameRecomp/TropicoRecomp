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

The fixes of Tropico are in `app/src/patches/tropico1/bugs.rs`.

## Reported, not traced

Nothing here was looked for in the program, unless it says so. Most need a saved game in which it happens.

**Tropico**

- Crashes: random ones in long games, during a rebel attack or a coup, near 2000 citizens, when a ship docks after a
  building that had requested workers was removed.
- Ships no longer dock, for example after a second strike of the dock workers.
- Factories ignore delivered raw materials; wood is lost when a lumber mill supplies a furniture factory and the dock.
- Builders do not build for years.
- The population shrinks above about 1450 although more are born than die (perhaps intended).
- Soldiers stay in alarm and starve; teachers quit at once whatever they are paid.
- Bankers' pay ignores the pay cap (the flaw "Cheapskate", the World Bank). Looked at: the World Bank's cap does go
  through all buildings when it is set; no fault was found there, but not everything that sets pay was read.
- The yearbook puts wages and maintenance together under "wages"; it loses its history after the editor was used.
- The French GOG release lacks 13 maps.

**Tropico 2**

- A crash after a won mission (the victory animation).
- Carriers do not fetch goods, for example from the mine to the smithy.
- "The Anarchist" is lost with more than the 150 captives asked for: rich captives do not count, the almanac counts
  them.
- The second ship is not recognised in the fifth mission of the campaign.
- The page of the demography overflows above about 200 captives (confirmed by the developer).
- The island's log repeats old messages about buildings after loading.
- The same strength can be chosen twice. Looked at: the page is a list with a box to tick for each strength, and the
  two are read from different lines of it; no way to choose one twice was found in this version.
- Games saved while paused were broken; the game's patch 1.2 corrected that.
