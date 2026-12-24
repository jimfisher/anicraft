# ADR 0148: Running ActionScript 1.0 and 2.0 from source

* Status: accepted (2026-12-23). Stages 1 and 2 are built, and stage 3 for buttons.
* Relates to: ADR 0013 (ActionScript compatibility), ADR 0052 (small logic), ADR 0120 and
  ADR 0147 (binary `.fla` files), backlog P-031, #293. ADR 0143 (the script language is the document's, not merged yet)
  decides where the language is stored; this ADR works with or without it.

## Context

Documents from before Flash CS3 usually carry ActionScript 1.0 or 2.0, and later ones may. AniCraft
opens binary `.fla` files from Flash 4 on (ADR 0147).
In them, frame scripts were kept but, before this ADR, none in ActionScript 1.0 or 2.0 ran:
`SourceScript::compiled` refused `ActionScript1or2` whole. A movie with a `stop()` played straight
past it. #293 asks for these scripts to run.

The simplest of these scripts only steer the timeline (`play`, `stop`, `gotoAndPlay`). Others add
variables, `if`, clip properties and `Math.random`, and some ask the loader how far it has got.

## Decision

1. **A second front end, not a conversion.** `anicraft_actions::as2` parses ActionScript 1.0 and 2.0
   source and lowers it to the script IR that `as3` lowers to. The player, Test Movie, the HTML
   export and the budgets stay one runtime (ADR 0013). The author's text is never rewritten.
2. **Rewriting the text as ActionScript 3.0 is refused.** It would leave two copies to keep in step,
   and a literal translation can run and still be wrong: `_alpha` counts to 100 where `alpha`
   counts to 1, and names that needed no declaration would.
3. **Whole or not at all**, as ADR 0013 says. A script that uses anything outside the subset doesn't
   run, and says what and where. The one exception is a call that only reaches outside the movie
   (`getURL`, `fscommand`) and whose arguments are plain values: it is ignored and noted, and the
   rest of the script runs. An argument that calls a function or changes a variable does something
   the movie may depend on, so a script with one is refused, and says why.
4. **Three stages, each useful alone.**
   * **Stage 1, timeline control:** `play`, `stop`, `gotoAndPlay`, `gotoAndStop`, `ifFrameLoaded` and
     `stopAllSounds`, on any clip: `with` and dotted paths (`_root`, `_parent`, `this`, a clip's name)
     are part of this stage. Scripts in `on (…)` are not; they wait for stage 3.
     `ifFrameLoaded` runs its block when the script's own timeline or the main one has the frame or
     label it names, as the whole movie is there from the start (a preloader is often a clip that
     waits for the main timeline). A frame past the end, a label that isn't there, and a frame the
     script works out are refused with the reason: the reference doesn't say what they give.
     `stopAllSounds` is a statement of its own in the IR.
   * **Stage 2, small logic:** variables that need no `var`, `if`/`else`, loops, functions, `trace`,
     the `Math` that ADR 0052 has, `<>` and the word operators (`and`, `or`, `not`, `eq`, `add`),
     and `_x`, `_y`, `_xscale`, `_yscale`, `_alpha`, `_rotation`, `_visible`, `_name`, `_xmouse`,
     `_ymouse`, `_currentframe`, `_totalframes`, `_framesloaded`.
   * **Stage 3, scripts on instances:** `on (release)` and `onClipEvent (load)`. Buttons are built
     (below); clip events aren't.
5. **Differences are lowered, not run differently.** Units are converted where a property is read or
   set (`_alpha`, `_xscale` and `_yscale` are percentages). A bare name inside `with` looks in that
   clip first.

## As built

* `anicraft_actions::as2` shares `as3`'s lexer and parser, which reads the older forms (`with`,
  `ifFrameLoaded`, the word operators) only when asked, so ActionScript 3.0 parses as before.
* A percentage is read to a ten-thousandth of a percent, so a scale of 0.55 reads 55.
* A bare variable or function inside `with` could be the clip's or the timeline's, which only the
  running movie knows, so such a script doesn't run and says so. Properties, methods and instance
  names there are the clip's.
* A frame number `ifFrameLoaded` names may be anywhere in the movie, as all of it is loaded, not only
  in the script's own scene. Inside `with` another clip it is refused.
* `random(n)`, `int`, `Number`, `String`, `Boolean` and `newline` were added to stage 2.
* **Player versions.** A script keeps the Flash Player its movie was published for
  (`SourceScript::player`), and `as3::ir::Rules` holds what changed with version 7. Up to 6,
  `undefined` is 0 in sums and nothing in text, text is true when it is a number other than 0, and
  upper and lower case are one. The importer reads the version from the `Version` publish setting
  of a binary `.fla`; a Flash 4 to MX file without one can't be for a newer player than 5 or 6. When the version isn't known (XFL, a script typed here) the rules are those of
  7, and names that differ only in case don't run. Instance names are always matched as written.
* **Other clips' variables** (`_root.score`, `hero.speed`) are read and set. One that no frame script
  of the movie sets is most likely set by a script that was left out, so reading it is a problem, not
  `undefined`. Members that clips and text fields have had since Flash Player 6 (`text`, `enabled`,
  `onRelease`) are refused: kept as variables they would do nothing.
* Reading from a clip that isn't there gives `undefined`, with a line in Output, and the script goes on.
* `getBytesLoaded()` and `getBytesTotal()` give one fixed number: the movie is wholly loaded, and there
  is no `.swf` to measure. A script that shows a size in bytes shows a made-up one.
* `_rotation` reads from -180 to 180, and `newline` is a carriage return, as documented.
* **Text fields that show a variable** (`anicraft_doc::bound`). The field and the variable are one
  text, both ways, as Adobe's reference describes: setting the variable changes the field, typing
  changes the variable, and one no script has set starts as the field's text. The name may be a
  path (`_root.total`). The slash syntax (`/clip:name`) isn't read, and such a field keeps its text.
* **Scripts on buttons** (`as2::button_handlers`). An event handler has an optional `script` beside
  its typed actions, so files saved before have none and open as they did. `on (press)`, `release`,
  `rollOver` and `rollOut` become the press, click, over and out events; each keeps the text between
  its braces as written. A button with any other event (`releaseOutside`, `dragOver`, `dragOut`,
  `keyPress`) is left out whole and counted. The script runs on the timeline the button is on. It may
  read any variable something in the movie sets, because a symbol holding the button can be on
  several timelines. A release over the button counts only if it was pressed there.
  For the same reason one that asks `ifFrameLoaded` is refused.
* **Rebuilt scripts** (ADR 0147) run like any other. A step the importer didn't know is a comment in
  them, so a script with one is refused: it would otherwise run with that step missing.
* Differences left: the player keeps `_alpha` in 0 to 100; a property set to no number stops the
  script; functions are there before their frame is reached; numbers become text with up to 17 digits
  where the older players gave 15; `Number("012")` is 12, where the reference says such text is octal.

## Open questions

* **Hidden layers.** Flash published them, scripts included. AniCraft leaves hidden layers out of the
  movie, so frame scripts there don't run (Output says so), which can stop an older movie working.
* **What a property set to no number did** isn't in the documents read, so that still stops the script.
* **Scripts on movie clips.** `onClipEvent (…)`, and `on (…)` on a movie clip, run on the clip itself,
  not on the timeline it is on, and `load` and `enterFrame` aren't events an instance has here. They
  are left out on opening, and counted.
* **Editing a button's script.** The Actions panel shows it and can remove it, but not change it.

## Not planned

Classes, `prototype`, `eval` and computed names, `loadMovie`, opening web pages (`getURL` is ignored, see
decision 3), networking, and a bytecode machine. ADR 0013's tier 3 is unchanged.

## Clean room

The first version was written from general knowledge of the language, then checked entry by entry
against these public documents, which corrected the player versions, `newline`, `_rotation`, `int` and
missing clips:

* Adobe, *ActionScript 2.0 Language Reference* (Flash CS5 edition): global functions (`on`
  among them), constants, operators, statements, `MovieClip` and `TextField.variable`.
* Macromedia, *Learning ActionScript 2.0 in Flash* (Flash 8): "About case sensitivity", "About text
  field instance and variable names", operator precedence, and appendix D on earlier players.
* ECMA-262, 3rd edition, for the conversions ActionScript shares with ECMAScript.

Results were also compared with movies a contributor made and published: the compiled actions in their
own `.swf` files, and those files played in a third-party player. No player's or decompiler's source
was read.

## Consequences

* After stage 1 a file whose scripts only steer the timeline plays.
* Files whose movie clips carry scripts of their own stay still there until stage 3 is finished.
* The two front ends share the IR, so a change to it has to keep both working.
