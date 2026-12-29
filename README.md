<p align="center">
  <img src="assets/branding/icon/export/hicolor/256x256/apps/io.github.jordiboehme.flatcraft.png" width="112" height="112" alt="FlatCraft app icon: a big block letter F stands up from a slate floor. The hole it left leans back to the right like a shadow, outlined by a magenta cut line">
</p>

<h1 align="center">FlatCraft</h1>

<p align="center">
  <strong>Your plotter, leveled up.</strong><br>
  You bought it, so you're in control: every setting, every cut, on your own computer.
  Pro results for every plotter. Agents welcome.<br>
  An open-source desktop app for cutting plotters. Bring in a design,
  place it on the mat and cut it. Or let your AI agent prepare the job through the built-in MCP server.
</p>

<p align="center">
  <a href="#status">Status</a> ·
  <a href="#what-it-does">Features</a> ·
  <a href="#ai-agents-mcp">MCP</a> ·
  <a href="#safety-first">Safety</a> ·
  <a href="docs/protocol/gpgl.md">Protocol notes</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="#sponsors">Sponsor</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/jordiboehme/flatcraft" alt="License: MPL-2.0"></a>
  <a href="https://www.bestpractices.dev/projects/18232"><img src="https://www.bestpractices.dev/projects/18232/badge" alt="OpenSSF Best Practices"></a>
  <a href="#status"><img src="https://img.shields.io/badge/status-production%20ready-brightgreen" alt="Status: production ready"></a>
  <a href="https://github.com/jordiboehme/crystalline"><img src=".github/badges/works-best-with-crystalline.svg" alt="Works best with Crystalline"></a>
  <a href="https://github.com/jordiboehme/flatcraft/stargazers"><img src="https://img.shields.io/github/stars/jordiboehme/flatcraft?style=flat" alt="Stars"></a>
  <a href="https://ko-fi.com/V7V31T6CL9"><img src="https://img.shields.io/badge/Ko--fi-support-FF5E5B?logo=kofi&logoColor=white" alt="Support on Ko-fi"></a>
</p>

![FlatCraft - your plotter, leveled up. Agents welcome. Free and open source. A teal cutting mat with a ruler, where a circle, a square, a star and then the FlatCraft wordmark itself are lifted off the mat in cut order 1 to 4. A dotted travel line runs from the home mark to each piece, and a short magenta cut mark shows where the blade starts on the wordmark.](assets/branding/banner.png)

You have a cutting plotter. It works fine. The software that drives it is about to stop working on your computer. That's how good machines end up in landfill: not broken, just abandoned.

FlatCraft is the way out. It works like a slicer for 3D printers: one preset per plotter, a material database that knows where to start, and your own settings on top. Alessandro Ranellucci with Slic3r and Josef Průša with PrusaSlicer showed how good that feels for printers. FlatCraft brings it to flat things.

One Rust app. No account, no cloud, no subscription. Where we're going, we don't need logins.

## What it does

- **Outlines that follow:** Offset draws a new outline outside, inside or on both sides of your design, with round or sharp corners. A sticker contour in one click, or one outline around a whole group of pieces. It also gives lines a thickness: handwriting or a centre line text becomes a shape you can cut, with round, square or flat ends. It follows the original when you move, resize or retrace it, and the original shows greyed out so only the outline is cut. Detach it when you want a plain shape.
- **Fix a shape in place:** double-click a design to go inside it, then move, resize, turn or hide one shape, or nudge a single hole. Your changes stay when you trace again or reload, as long as the shapes still match. Break apart splits a design into separate objects.
- **Arrange like a slicer:** move, scale, rotate, mirror, align, distribute, group, and copy in rows or in a circle. Cut, copy and paste objects, also between project tabs: paste in place, or right-click the mat and pick Paste here. Paste from other apps: shapes (SVG or PDF) at their true size, pictures traced, words as text in their font; Copy gives other apps the cut lines as SVG, PDF and PNG. Drag and it snaps: to the grid, to the edges and centres of other objects, to equal gaps in a row and to the same size as another object, with a thin line that shows what caught. Hold Control on a Mac (Ctrl on Windows and Linux) while you drag to place freely; let go and it snaps again. No node fiddling: bring it in, place it, cut it.
- **Arrange once:** packs the selected objects onto the cutting area in one click, around everything else.
- **Auto-arrange group:** draw a frame (it snaps like a shape you draw) and the group keeps its objects packed tight or in a tidy grid, live. Change anything and it arranges again. Happy with the layout? Turn it into a normal group.
- **Auto-copy group:** select one object or group and draw a frame, with the same snapping: it fills with linked copies, as many as fit, or set a count and they flow to the frame's shape. Change the original and every copy follows. Happy with the layout? Turn it into a normal group and fine-tune single copies.
- **Text in your own fonts:** press T, click on the mat and type, in any installed font, Arabic and Hebrew included. It stays editable while it is text. Cut it as an outline, or draw it as a centre line with a pen. Single-line pen fonts are spotted and drawn once per stroke. The outlines are saved, so the project opens on any computer. Convert to paths turns it into plain shapes when you want to edit the letters. Hello, world, now in vinyl.
- **Handwriting:** pick Handwriting in the Create group, click on the mat, type a few lines and press Apply. A small neural network writes them stroke by stroke, right on your own computer. It is no font: every writing is unique, and "Write it again" gives you another take. Umlauts, accents, ß, digits, punctuation and signs like € and @ work. Emoji, Greek or Cyrillic do not, and FlatCraft says so instead of leaving a gap. It is made for a pen; to cut the words out of vinyl, give them a thickness with Offset. Number 5 is alive, and writing thank-you cards.
- **Your own hand:** if you have a model of your handwriting, add it in Settings, up to 20 of them. Then pick one below the words like a font, with a sample of each. FlatCraft keeps its own copy of the model. A project keeps only the name of the hand, never the model: handwriting is private. FlatCraft does not make a model from a photo or a scan. [Gargot](https://github.com/jordiboehme/gargot#teach-it-your-hand) trains one from lines you wrote with a digital pen, and that is a job for the command line. If you have a Supernote and a Mac, [Notedown](https://github.com/jordiboehme/notedown) does it for you. Models from Ductus (.pth) work, too.
- **Shapes:** a line, rectangle, ellipse, polygon, star or heart, drawn right on the mat with the same snapping as a move. Press N, R, E, P, S or H, or pick one under Shapes in the ribbon. Shift keeps a shape square or regular (a line in 45 degree steps), and Option on a Mac (Alt on Windows and Linux) draws it from the centre. They stay editable: change the size, the corner radius, the sides or the points any time. Resize a rounded rectangle and its corners stay round. A drawn line starts as a fold line, ready for a card or a box. Convert to paths when you want plain lines. Twinkle, twinkle, little star.
- **Bridges for stencils and cut-out letters:** press B and drag across a cut. A bridge only shows up where it crosses waste, so the middle of an O stays in your paper stencil, or the dot stays on its i. Auto bridges finds every part that would fall out and holds it with one or two bridges, with a live preview. The check tells you before the blade does. Keep the hole in the doughnut.
- **Agents welcome, blade stays yours:** an agent can prepare jobs and send them to your plotter, to File Output or to your cutter's app. It can't change your preferences. A cut started by an agent waits for your click in the window, or for a setting you turned on yourself.
- **Import in true size:** SVG in px, mm or inches, PDF, Illustrator files (.ai) and DXF come in at the right size. PNG, JPEG, WebP and GIF are traced into cut outlines. Pick or drop several files at once: they lie side by side, and one button puts each back where its file has it, for layers like one SVG per colour. The Trace dialog shows a live preview and counts the specks it cleans up, so dust on a scan doesn't turn into confetti.
- **All pages, and files from Illustrator and CAD:** a PDF with several pages opens a window with a small picture of each page. Tick the ones you want, and each page becomes its own object. The artboards of an Illustrator file work the same way. A DXF does not always say if it was drawn in millimetres or inches. Then FlatCraft asks: it shows the drawing with its size in both, and you pick. Some things stay out. Pictures inside a PDF are not cut, so import the picture file itself and FlatCraft traces it. Parts hidden behind a mask come in whole. Texts and points in a DXF are left out, and FlatCraft says how many. An Illustrator file has to be saved with "Create PDF Compatible File" switched on. A mix-up of units once cost NASA a Mars orbiter. Your drawing gets a question instead.
- **Cut what you mean:** four cut modes per object. All lines cuts every line as drawn, Object outlines only the outside of each object, Merged outline one outline for shapes that overlap, and Visible outline only what you can see, even where one object covers another. Strokes are cut on Auto, as a Centre line or around their Outline. An object can have its own overcut, or follow the material. The canvas shows every shape the way it will be cut.
- **Fold here, tear there:** every line can be Cut, Fold, Tear-off, Dashed or None, on a whole object or on single lines inside it. Fold and Tear-off fit their dashes to each line, so ends and corners come out clean, and a dash is never shorter than your blade can cut. Dashed lines in your SVG or PDF stay dashed. None lines stay on the canvas, dotted, and are not cut. Move lines to step sends the fold lines of a box to a second step with a light force, and back again. Only Cut lines make pieces, so a perforated sticker stays on its sheet.
- **Steps, like layers:** split a job into up to 9 steps, each with its own colour, tool (blade or pen), material, force, speed, passes and blade setting. Draw the numbers with a pen, swap in the blade, cut the stars around them. The Objects list shows each step as a coloured heading with an eye; the step you work on sits on top and the others fade back, so stacked shapes stay easy to grab. Option+1 to Option+9 on a Mac (Alt on Windows and Linux) picks a step, and Option+0 or Alt+0 shows them all. File Output writes one file per step, named `<job>-<n>-<step>`. The export machines and File > Export write one file with a layer per step, and File > Export draws each layer in the colour of its step. The Simulator plays the steps with a pause card between them: what you do by hand ("Turn the blade cap from 3 to 6.") and what FlatCraft changes on its own (force, speed, passes). On a plotter, the start check stops between the steps and says the same. A pen step draws every line as it is, with no blade tricks and no weeding. Only one step? Set its Tool to Pen in the Job card and the whole job is drawn. Pit stop, tool swap, back in the race.
- **Blades and pens, per machine:** a 45 and a 60 degree blade and your favourite fineliner can share one plotter. Press "Add tool..." on the Machine tab in Machines: a blade keeps its own offset, a pen its own speed and force, and where FlatCraft steers the blade itself it asks once which one is in. On those plotters you can also pick a blade by its maker and name, from Roland to Summa, and its offset follows. A blade step on "Automatic" takes the blade this material was last cut well with, else the one that was last in the machine, and you can pick another in Prepare. The start check says what to swap before anything moves, like "Take out the 45° blade and put in the 60° blade." Choose your weapon.
- **One step per colour:** import an SVG or PDF with several colours and FlatCraft offers to make one step per colour. The start check then asks for the red sheet or the blue one. Stickers on top of each other stay whole. Later you find it as "Split by colour" in the Edit list. Give any step the colour of its vinyl, and you see your design in colour in Layout, Prepare and Jobs.
- **Projections:** Project into step puts a live copy of an object into another step, like projected geometry in CAD. It follows the original's shape, place and size, and gets its own settings and an outline of its own. Detach from original makes it a plain object again. Kiss cut the sticker art in step 1, weed it and put on transfer tape, then cut a border around the projection through the backing in step 2. Move the art, and the border follows like a loyal sidekick.
- **Iron-on without the flip-flop:** material cut from the back, like iron-on vinyl, is mirrored when it is cut, never on your canvas. Prepare asks once per job: Whole layout, Each group in place, or Off. Layered iron-on keeps every layer in register, and Send waits until you answered. Exports for other cutter apps stay the right way round.
- **Keep what you need:** keep the pieces, the sheet as a stencil, or both. FlatCraft plans the weeding for you, with boxes and lines that make the waste easy to peel off.
- **Hints, not walls:** tiny shapes, objects that nearly touch, iron-on mirrored twice (once by hand, once by the cut), a material you never cut before. FlatCraft tells you and offers a fix, but your creative layout is never blocked.
- **Mats that know their grid:** every mat has a printed grid with an origin you can calibrate, and a colour you can pick. FlatCraft's 0,0 is the 0,0 printed on your mat, so what you see on the canvas is where the blade goes. No mat? Pick the Roll: set its width on the Job card, and it is as long as your design.
- **Rolls start at the origin:** no more wasted vinyl. FlatCraft moves the whole job to the corner where the knife waits, 5 mm from the edge, so only the size of your job counts and not where it lies in Layout. A yellow band with arrows in Prepare shows where the roll starts. Drag it to set your own distance, 0 works too, or right-click it for the rest. "Start at the origin" next to the mat turns it off. When the job is done, a vinyl cutter stops behind the last cut. Some cutters begin the next job there, others go back to the old origin, so set the origin again before the next job. With "Start at the origin" off, the head goes back to the start after the job, unless the roll comes from behind. Your cutter only takes rolls? Say in Machines if the roll comes from behind or from the front. FlatCraft turns the job to match and never mirrors it.
- **Linked source files:** FlatCraft remembers where a design came from. Changed it in another app? Reload. Moved it? Reconnect. Done with it? Unlink. The project keeps its own copy, so a missing file never breaks a project.
- **A workspace for each part of the work:** switch with the tile at the top left or with Cmd+1 to Cmd+7 (Ctrl on Windows and Linux).
  - **Home:** start a project, open one or try a sample, to cut or to draw with a pen.
  - **Layout:** arrange your design.
  - **Prepare:** pick machine and material, check the plan and send.
  - **Jobs:** your cut list, what runs now, what comes next and what ran lately, with a large preview.
  - **Journal:** every job you ever sent.
  - **Materials:** every material with your setting and FlatCraft's suggestion.
  - **Machines:** your machines, their plotter presets and their mats.
- **Prepare, all on one screen:** the bar on top holds Machine, Material, Mirror, Cut order, Weeding and Show. The plan is on the right, and Send is the one big pink button. Its menu has "Send selected only", which sends just what you selected, once, and "Save as file...", which writes the job for a USB stick. The Machine list has your machines, a Simulator for each plotter model among them and an Add entry for each kind you do not have yet. In a narrow window a compact Send stays in reach.
- **Crash? No sweat:** FlatCraft keeps a recovery copy of every project with unsaved changes, and Home offers it after a crash. Your own file is never touched until you save.
- **Cut over USB:** plug in a Silhouette plotter or a printer-class HPGL vinyl cutter (Jinka XL Pro, Skycut / MakerCraft, Vevor EH-720TS and SK-720T, USCutter MH MK2), switch it on and add it in Machines. Several cutters share one USB id, so you pick your model. FlatCraft lists the plotters it sees on USB and remembers which one is yours. Machines says whether it is connected. The Cameo 2 is tested. The other Silhouette models speak the same language, so they should work, and they say "Untested" until someone has cut with them: start with a test cut and tell me how it went. The HPGL cutters never answer back: FlatCraft asks you before each job whether the knife is at the origin, and speed and force stay on the cutter's panel. The Jinka XL Pro 721 and 1351 are tested, the others say "Untested" too. A Silhouette plotter cuts on after the last byte, so FlatCraft follows it until it is really done: it shows "Sent" for what went down the cable and "Cutting" for what the plotter does with it. A job you stop or cancel on the plotter's touchscreen leaves the head where the job ended: FlatCraft asks you to press Eject before the next job ("I pressed Eject"). Only a write that broke off halfway asks for more: FlatCraft sends nothing more to that plotter until you switch it off and on and click "I turned it off and on again". On Linux, a udev rule lets you use the plotter; the Machines panel shows it when the plotter is not found. Plug in and rock on. See [Supported machines](#supported-machines) for every model and its status.
- **Cut from a USB stick:** many roll cutters cut a file straight from a stick, so no computer has to sit next to them. Open the menu beside Send and pick "Save as file...". FlatCraft writes the job as a `.plt` (HPGL) or `.gpgl` file, one per step, with the blade offset and your preset already in it, and the name says what to load. A job under Recent in Jobs has it too, in the menu beside "Run it again". Recent and the Journal show it as "Saved as file" and never as cut, and you can rate it once you have cut it. Not every plotter reads such a file, so try a small one first. [Cutting from a USB stick](docs/plotter-support.md#cutting-from-a-usb-stick) says what I know.
- **Send it and keep working:** every plotter, File Output and export target is a machine with its own queue, like printers. Jobs shows them all: the job that runs with its progress and Stop, the ones that wait their turn and the latest ones that ended, where you rate a cut or find a written file again. Settings says how many it keeps. The Machines panel docks in Home, Layout and Prepare and folds to a slim rail when you need the room. It says "1 waiting for you" at a glance, for example when File Output needs a folder, and a click leads you to that job.
- **Cut several designs together:** twenty logos in twenty files, and one roll of vinyl? Right-click a design and pick "Put on the cut list". In Jobs, tick the designs and set how many you need of each. FlatCraft packs them on one mat or roll, you see the sheet before anything moves, and "Cut together" makes it one job. What does not fit stays ticked for the next sheet. A design stays on the list until you remove it, so you can cut it again. Designs, assemble!
- **Cut beside what is already cut:** one small sticker out of a big sheet of vinyl, and the rest is waste? Leave the vinyl on the mat, the next job goes beside it. Switch on "Place next to earlier cuts" on the Job card, press "Pick..." and tick the jobs that are already on the sheet. They show in grey on the mat, and what FlatCraft places keeps clear of them, also when you cut several designs together. This is for mats and for plotters on USB. A job from an older FlatCraft can't be used, it kept no outline of what it cut. Load the mat the same way as before. It never lies exactly as it did the last time, so new cuts keep a distance: 5 mm, or what you set. FlatCraft can't see the mat, it only knows what you tick. Reduce, reuse, re-cut.
- **Run it again:** one letter got lost while weeding? Pick the job under Recent in Jobs and press "Run it again", for the whole job or for one step. FlatCraft sends exactly what it sent before, also when you changed the design since then. It works after a restart too, as long as the job is under Recent. If the machine changed, the start check lists what is different. On a roll it may miss the old lines. To go over the lines twice, set more passes in the step.
- **Change a plotter preset:** a machine is what you send jobs to, and its plotter preset holds the values, like the blade offset. In Machines, just change the value and press "Save for" your machine. FlatCraft makes your own copy, and the built-in preset stays as it is. When a machine has several presets, you pick one in the machine menu of Prepare. Machines also knows the tools of each machine: "Add tool..." on the Machine tab adds a second blade or a pen, and "It is in the machine" says which one sits in the holder. A fresh blade goes in? Press "I put in a new blade", or "This blade is new" once you have a tool list. FlatCraft then counts the metres since, so a worn blade is not taken for a hard material.
- **A check before the knife moves:** when a cut reaches the front of its queue, its start check shows up as a card in Jobs, right under the step that waits: the machine (connected or not), the mat with your design on it, the material with speed, force and passes and where they come from (your setting or FlatCraft's suggestion), and the blade setting. Two machines can wait at the same time, each with its own card. "Not now" folds the card, and Enter or Escape do nothing to it, so the knife waits for your click on Start cutting, or for an agent when you allowed agents to start jobs. If the design has no file yet or has unsaved changes, the start check offers to save it first, over its file or as a new dated copy, so the journal always points to a file that matches the cut. File Output and the export machines offer the same above Send. Settings can turn the offer off, and an agent's send never saves anything.
- **Your plotter, even if FlatCraft can't drive it:** export machines write a file your machine's own software opens: Cricut Design Space (SVG), Silhouette Studio Basic (DXF), Silhouette Studio Designer (SVG) and Brother ScanNCut (SVG).
- **File Output:** the exact bytes the plotter would get, plus a readable listing that names the object, path and pass of every command. Think G-code for your plotter. It's the default device, so nothing moves by accident. The first time you send, FlatCraft asks for a folder and remembers it for next time. You can also set the machine to ask every time. The folder belongs to the machine, not to the app preferences. FlatCraft never makes a folder on its own; you can make a new one in the folder picker. Speaks HPGL too: set the Format of File Output to HPGL in Machines (or add an HPGL file machine) for most vinyl cutters, plain, with pen select or one command per line. FlatCraft steers the blade and adds the overcut itself, so the `.plt` file is ready to cut. Some vinyl cutters also take HPGL straight over USB, see Cut over USB above.
- **One app, many plotters:** every plotter gets a preset: the language it speaks, how it connects and what it can do. A new plotter is a new preset, not a new app.
- **A material database:** it ships with the app: 14 kinds of material in four groups, with maker products like ORACAL 651 under their type. Each one has its speed, force, passes, blade setting, overcut, mat grip and how the blade takes a corner (Turn in place, or Lift and overshoot). The Job card shows two lines under the material: your setting, and FlatCraft's own suggestion with a word for how sure it is ("Starting guess" for a material nobody rated yet). Your setting always wins, and the suggestion stays in view next to it. A setting belongs to its blade, so a blade swap never passes off values made with another blade as yours. Force numbers are translated through grams, so a Cameo 2 force of 10 means about 70 g. For a single job, just set other values. See [the material guide](docs/materials.md).
- **How did it go?** After a cut on your plotter, the note that says it is done has one-tap buttons: Too shallow, Worked, Too deep and More... (Rate... for a job with several blade steps or a force ladder). One tap keeps the answer, and Change... on the thanks note opens the full question. A cutter FlatCraft cannot see finish (a plotter with an Eject mark, or an HPGL cutter that never answers) gets no buttons: you rate that cut later in Jobs or in the Journal. After any other job that ran to the end, press "Rate this cut" in Prepare. It asks two short questions for each blade step: did it cut through the material, and is the backing sheet (or the mat) cut or marked? The answers say Worked, Too shallow or Too deep. A cut that worked becomes your setting for that material on that machine. Worked, Too shallow and Too deep also move FlatCraft's suggestion. "Something else went wrong" stays in your log and moves nothing. A force ladder gets a grid instead: one row per square, with the columns "Not through", "Through, backing fine", "Backing cut" and "Skip". Rate the squares you peeled and skip the rest: a skipped square is not stored. You can also rate a cut later in Jobs, a File Output job too.
- **Journal:** every job you ever sent, kept for the long run. Find one by date, search or filter, rest the mouse on its small picture to see it large, see its file and the settings of every step, and press "Use these settings" to cut it again the same way. Keep a job as a recipe and it sits at the top of the list and on Home under "Make it again": one click opens the file and puts the settings back. Give any job notes: the roll, the room, what to change next time. Remove the jobs you do not want to keep: Undo or Put back brings them back. Going back to FlatCraft 0.1.0 or 0.2.0 for a while? They still trim their cut log without keeping an archive, so old unrated jobs can drop out of the journal, and they still list jobs you removed. Keep a copy of your config folder first. Back to the future, but with a backup.
- **Materials:** every material with your setting and FlatCraft's suggestion for your machine, in a list you can search, filter and sort. Pick one to see its details: the range that cuts, how sure FlatCraft is, the facts, the tips, your notes and every rated cut. "Use this material" puts it on your step, and a line at the top says which one that is. You can also save a setting you already know, or cut a force ladder and narrow it down. Add a result writes down a cut you made with another app. Make your own materials there too, or a copy of a built-in one to change its facts. Your own material can turn on Steady feed, the plotter's track enhancing for long or heavy runs (on the Cameo 1, Cameo 2 and Portrait 1). The Graph shows speed across and force up: each type is a shaded area, and every rated cut is a mark (round for worked, a triangle for too shallow or too deep). A fresh install shows the 14 types as shaded areas and no dots yet. Pick a material to see its starting value and where FlatCraft would start; the dots come with your rated cuts. Export machines show "-" for the values, because they cut from their own app. Everything stays on your computer: the database ships with the app, and sharing and online updates are not part of it yet.
- **Know it already? Close it:** hints you do not need have a small X, with an Undo right behind it. They come back when you want them, and nothing that stops a cut or leaves part of it out can be hidden.
- **Samples worth making:** 18 of them, one click away on Home. Ten are to cut: a rocket with a stand, space stickers, labels for tapes, floppy disks, kitchen jars and parts boxes, warning signs for the workshop, a folded paper star and more. Eight are to draw with a pen: a treasure map, the Solar System and six sheets for the workshop wall, from screws in true size to the stitches of a sewing machine. The pen drawings come for A4, A4 landscape and 12 x 12 inch paper. Each sample opens as a copy, so change what you like. Glue not included.
- **Test patterns and a capture tool:** Test patterns on Home opens a project with a test pattern; Test pattern in the Create group of the ribbon or in the File menu adds one to the project you have open. It moves like any other object. Start with the Quick check for the usual force and blade check, pick Everything for a new machine or blade, or the Peel test alone for a corner of the sheet. Force only adds the force ladder: small squares, each cut at its own force in a short run of its own, with that force cut under it, so you peel them and pick the best one. Switch single tests on and off, then drag its sides to fit any leftover piece; the tests re-pack as you drag. You know each test by its shape: the number of each test is on the screen only, never cut, and the reading guide in Prepare says what to look at and which setting to change. New material? Cut the test puts the peel test on a free spot of the mat and cuts only that. No room left on the mat? Then the peel test or the force ladder goes into a new project with the same machine, mat and material: load a spare piece and press Send. The next Send leaves the test out and cuts the rest; Put it back if you want it cut again. And `cargo xtask capture`, which turns a Wireshark recording of the vendor software into test fixtures, for the clean-room protocol work.
- **Cut quality first:** holes before outlines, so a piece never moves before it's done. An overcut that closes every shape. Passes that finish one shape, lap by lap, before the blade moves on. Pick the cut order in Prepare: Quality, Fast or Outlines last.
- **A knife simulator:** a drag knife's tip trails a little behind the head, so it can cut a corner short or start off the line. FlatCraft runs a model of the blade over the whole job and lists the worst spots; click one to zoom in. With Host knife compensation it also grades the job Good, Fair or Poor. On a plotter that corrects the knife itself (the Cameo 2's default `FC18`) it shows two lines: "Your plotter: Not graded" and "With FlatCraft's correction" with the grade you would get with Host. "Show FlatCraft's path" draws that path. Open it with Simulate beside Play, or View > Simulation. Compare strategies runs all three cut orders side by side: grade, worst miss, travel and time. Play the simulated cut like a video: at 1x the whole job takes about as long as on the plotter (an estimate until it is measured), from 0.25x to 4x, with a clock for the job time. Or pick a Simulator as your machine and send the job there: the blade cuts on the holodeck in real time, and nothing real is cut. The numbers for a fixed set of jobs are in the [quality benchmarks](docs/quality/benchmarks.md). "Measure twice, cut once."
- **FlatCraft steers the blade, if you want:** a plotter usually corrects the knife itself (Firmware compensation, `FC18` on a Cameo 2). Set Knife compensation to Host in its preset in Machines, and FlatCraft moves the blade holder so the trailing tip lands on your line: an arc at every corner and a clean start for every cut, with the extra moves in the waste. Each blade step begins with a short curved warm-up cut in the waste that turns the blade, when there is a free spot for it. The larger the blade offset, the larger the curve. The head goes through a small curve in one move. At sharp corners and tight curves it slows down, on a plotter that takes its speed from FlatCraft. Careful cutting takes longer, and "Slow down at corners" in the preset turns it off. Where rounding to plotter steps pushes a move into a piece you keep, FlatCraft tells you. FlatCraft then sends `FC0`, so the knife is never corrected twice. Not sure yet? On a firmware plotter, the simulation shows the grade you would get with FlatCraft's correction.

### A look inside

![FlatCraft's Layout workspace in the Light theme with the Make something sample. The Layout tab of the ribbon is on top, the Objects list on the left, the Job panel on the right with Machine, Mat and Material, the box "Place next to earlier cuts", then your setting and FlatCraft's suggestion, and the pink Go to Prepare button at its foot. The Objects list has four steps: blue card, orange card, a pen and white card. On the 12 x 12 inch mat "DOWNLOAD AND MAKE SOMETHING!" is cut as a stencil, with Auto bridges holding the middles of letters like O, A and D. Below it are two ringed planets and a rocket in blue and orange card with an outline for their white backs, two sparkles and the stand of the rocket with a dashed fold line. A pen draws "ONE SMALL CUT FOR A MAKER" as Centre line and "and one giant mess on the table." in Handwriting. A row of stars made by an Auto-copy group fills the bottom.](docs/images/layout.png)

*Layout: the bundled Make something sample. A stencil headline held by Auto bridges, planets and a rocket in two colours of card, a line in Centre line, one in Handwriting and a row of Auto-copy stars. Load it, place it, cut it.*

![The Layout workspace in the Light theme with a birthday card on the mat. Inside its outline with round corners stand two lines in handwriting: "Happy birthday, Anna!" and "Live long and prosper." They are selected, so the Handwriting section is open on the right, with the words, Hand, Size, Line spacing, Align, a Neatness slider from wild to neat, and the buttons Apply, Write it again and Convert to paths. The Objects list has two steps: Write with a pen and Cut out with the blade.](docs/images/handwriting.png)

*Handwriting: type the words, press Apply, and FlatCraft writes them. A pen draws the lines in the first step, the blade cuts the card out in the second. Not the hand you had in mind? Write it again.*

![FlatCraft's Prepare workspace in the Light theme with a rocket, a planet and stars in yellow, red and turquoise vinyl. The Prepare bar on top has the groups Machine, Material, Mirror, Cut order, Weeding and Show. The cuts of the yellow step have their order numbers, a dot where each one starts and an arrow for its direction, and dotted lines show the travel. The Plan panel on the right lists the three steps with their time, the details and the pink Send to Cameo 2 button. A playback bar runs along the bottom.](docs/images/prepare.png)

*Prepare: one screen for the whole job, here with one step per colour. Numbers for the order, arrows for the direction, a dot where each cut starts, dotted lines for the travel, holes first. Send is the one big button.*

![Prepare with a roll on a Jinka XL Pro 721 in the Light theme. A yellow band with dark arrows lies along the lower edge of the roll, with a dot at its right end and the words "Start of the roll". A shop sign in light turquoise vinyl, a cup over the words GOOD COFFEE, stands right above the band, close to its right end.](docs/images/prepare-roll.png)

*A roll in Prepare: the yellow band shows where the roll starts, and the job sits right at it.*

![The Jobs workspace in the Light theme. The large preview shows the red step of a design in three colours on its mat: a rocket and a moon, with their width and height. In the list on the right step 1, Yellow, is done and step 2, Red, waits. Its start check says to load the red vinyl and shows the machine and the mat with the whole design. Above it the cut list is still empty. Not now, Stop the job and Start step 2 are at the foot of the list.](docs/images/jobs.png)

*Jobs: yellow is done, now it asks for the red sheet. The knife waits for your click. It's a print queue for knives.*

![The Jobs workspace in the Light theme with a cut list on the right. A rocket, a coffee cup and a star are ticked, with 3, 2 and 5 pieces. A name tag is dimmed: "Other material: Cardstock (light)." The large preview shows the ten turquoise pieces packed on a roll 300 mm wide for a Jinka XL Pro 721, with their width and height. At the foot are "Place next to earlier cuts", dimmed because this is a roll, the sum "3 designs, 10 pieces", the gap of 5 mm, "May turn the pieces", "Edit in Layout" and the button "Cut together".](docs/images/cut-list.png)

*The cut list: tick the designs, set how many you need, and FlatCraft packs them on one roll. One click, one job.*

![The Machines workspace in the Light theme. Your machines are listed on the left, each with a green dot: a Cameo 2, a Jinka XL Pro 721, File Output and a Cricut export machine. The tab Presets shows the plotter preset of the Cameo 2 with its values for the blade, speed and force, size and direction. The blade offset is changed to 0.5 mm, so the buttons Save for Cameo 2 and Revert are on top. The tabs Machine and Mats are beside it.](docs/images/machines.png)

*Machines: what you send jobs to, with its plotter preset, its mats and its blade. Change a value and save it for your machine.*

![The Materials workspace in the Light theme. On top the bar with View, Values for, Find and Yours. The list shows the types and products with the columns Brand, Product, Type, Your setting, Suggests, Blade and Confidence. Copy paper is picked: its row has your setting 5 · 11 · 1 and the confidence A few cuts. The details on the right show Your setting and FlatCraft suggests with the range that works, and the actions under them.](docs/images/materials-list.png)

*Materials: every material with your setting and FlatCraft's suggestion for your machine. Search, filter, sort, pick.*

![The Graph in Materials in the Light theme. Speed in mm/s runs across, force in grams goes up, with the Cameo 2's own numbers on the top and right. Each type is a shaded area. ORACAL 651 (EU) is picked: its rated cuts are marks, round for worked and triangles for too shallow and too deep, filled for your own cuts and outlined for reports. A ring with a dot marks Start here.](docs/images/materials-graph.png)

*The Graph: speed across, force up, every mark a real cut. The map of where each material cuts.*

!["How did it go?" over Prepare in the Light theme, after a job of permanent adhesive vinyl and a force ladder of copy paper. For the vinyl it asks "Did it cut through the material?" (Yes, all the way) and "Is the backing sheet cut or marked?" (No, or a faint line), and says This counts as: Worked. Below it the force ladder's grid, one row per force from 7 to 13, with the columns "Not through", "Through, backing fine", "Backing cut" and "Skip". Cancel and Save at the bottom.](docs/images/rating.png)

*How did it go? Two questions per step and a grid for the force ladder. A cut that worked becomes your setting.*

<table>
  <tr>
    <td width="33%"><a href="docs/images/home.png"><img src="docs/images/home.png" width="280" alt="FlatCraft's Home: New project, Import design, Open and Test patterns, and the samples with their pictures in two rows, To cut and To draw with a pen."></a></td>
    <td width="33%"><a href="docs/images/prepare-dark.png"><img src="docs/images/prepare-dark.png" width="280" alt="Prepare in the Dark theme, with the same design in three colours, its cut order and the pink Send button."></a></td>
    <td width="33%"><a href="docs/images/simulation.png"><img src="docs/images/simulation.png" width="280" alt="The knife simulation in Prepare on a Cameo 2: the blade path in blue on the mat, the lines Your plotter: Not graded and With FlatCraft's correction with its grade, the numbers of the simulated cut, and the strategies Quality, Fast and Outlines last side by side."></a></td>
  </tr>
  <tr>
    <td><sub>Home: start new, open a project or try a sample.</sub></td>
    <td><sub>The Dark theme, for late night cuts. Back in black.</sub></td>
    <td><sub>The knife simulator: the grade with FlatCraft's correction, the numbers and three cut orders side by side. Clean cut, Mr. Sulu.</sub></td>
  </tr>
</table>

## FlatCraft remembers, so you don't have to

Built with ADHD and other neurodivergent makers in mind: in hyperfocus nobody takes notes, so FlatCraft takes them for you.

> "The Only Difference Between Screwing Around and Science Is Writing It Down" (Adam Savage)

![The Journal workspace in the Light theme: a table of jobs over several months, each with a small picture, its material, its machine, how it ended and its rating. The recipe "Felt coasters, the good ones" sits at the top and is picked. Its details show the settings of the step, its rating, a note and a Make it again button.](docs/images/journal.png)

*The journal: every job you sent, with its settings and your notes.*

- **The journal:** every job you ever sent. Find it by date, material or machine, see its settings and cut it again the same way.
- **The save offer:** send a design that is not saved, and FlatCraft offers to save it first, so the journal points to a file that matches the cut.
- **Your last good cut:** the start check says what differs from your last good cut of this material on this plotter, and "Use those" puts the old values back.
- **One-tap rating:** after a cut on a USB plotter with one blade step, the end note has Too shallow, Worked, Too deep and More... One tap and FlatCraft knows. A cutter that never answers back, like an HPGL cutter, gets no buttons.
- **Recipes:** keep a job as a recipe. It sits on Home under "Make it again", and one click opens the file with the settings back in place.
- **Notes:** write what to change next time on any job. An agent can add a note too, by voice or by text.
- **Waiting:** a job that waits for you puts "Waiting:" in the window title. Outside Jobs a short notice says so, with "Show in Jobs", and the workspace tile shows an amber count of what waits for you. After ten minutes in the background the Dock icon bounces once, or the taskbar button flashes once. Then it stays quiet.

## Status

Ready for real work. 0.5.0 is the current release, and FlatCraft keeps growing with every one.

FlatCraft prepares every job and cuts it: import, arrange, pick a machine and a material, check the cut and play it on a knife simulator first. The simulator grades the job. A plotter that steers the knife itself (the Cameo 2 with `FC18`) gets no grade of its own, so FlatCraft shows the grade with its own correction next to it. The job goes over USB to a Silhouette plotter or a printer-class HPGL cutter (the Cameo 2 and the Jinka XL Pro 721 and 1351 are tested, the others are marked "Untested"), to File Output, byte for byte what the plotter would get, or out as a file for your cutter's own app: Cricut Design Space, Silhouette Studio or ScanNCut.

It's built in the open, one reviewed task at a time, and it keeps evolving: more plotters, more tools, more ideas from the people who use it. Star the repo to follow along. Don't stop believin'.

### Supported machines

<!-- machines:start -->
Tested means someone cut with it. Untested means FlatCraft speaks its language, but nobody has cut with it yet: start with a test cut and [tell me how it went](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml).

| Brand | Model | Connection | Status |
| --- | --- | --- | --- |
| Brother | CanvasWorkspace | File for the maker's app | File export |
| Cricut | Design Space | File for the maker's app | File export |
| Jinka | XL Pro 1351 | USB | Tested |
| Jinka | XL Pro 721 | USB | Tested |
| Silhouette | Cameo | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 2 | File Output | Tested |
| Silhouette | Cameo 2 | USB | Tested |
| Silhouette | Cameo 3 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 4 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 4 Plus | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 4 Pro | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 5 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 5 Alpha | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo 5 Alpha Plus | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Cameo Pro MK-II | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Portrait | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Portrait 3 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Portrait 4 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Silhouette | Studio Basic | File for the maker's app | File export |
| Silhouette | Studio Designer Edition | File for the maker's app | File export |
| Skycut | C16, C24, D24, MakerCraft | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| USCutter | MH-365, MH-721, MH-871 MK2 | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Vevor | EH-720TS | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |
| Vevor | SK-720T | USB | [Untested](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml) |

#### File output

| Format | Status |
| --- | --- |
| HPGL | Works with any cutter that reads HPGL files |
| HPGL with pen select | Works with any cutter that reads HPGL files |
| HPGL, one command per line | Works with any cutter that reads HPGL files |

Your machine is not here? The [compatibility notes](docs/protocol/research/compatibility.md) list the machines FlatCraft does not drive yet.
<!-- machines:end -->

### Coming up

No dates. It ships when it cuts clean.

- **A calibration and mat assistant** that measures your mat's grid for you and knows the mats of different brands.
- **Know your blade:** a test cut assistant that finds your blade's real offset.
- **Short hover cards** for people who already know their way around.
- **Print it:** send a design to your normal printer, on one page or in true size over several pages to glue together, like a sewing pattern.
- **Print and cut:** your printer puts the colours on the sheet, then your plotter cuts it out.
- **Machine plugins:** new machines come as plugins, so you don't have to wait for the next FlatCraft.
- **Wi-Fi for USB plotters:** [Maker Uplink](https://github.com/jordiboehme/maker-uplink), a small ESP32 board, plugs into your plotter's USB port and lets FlatCraft cut over Wi-Fi.

## Install

Every release has its files on the [releases page](https://github.com/jordiboehme/flatcraft/releases/latest). The links below always get the newest release.

Want to try what's next? The [main build](https://github.com/jordiboehme/flatcraft/releases/tag/main-build) has the newest changes from main, before they are released. It can have bugs, so keep a backup of your projects.

**macOS** (Apple silicon and Intel, macOS 11 or newer). With Homebrew:

```sh
brew install --cask jordiboehme/tap/flatcraft
```

Or download [FlatCraft-macos-universal.dmg](https://github.com/jordiboehme/flatcraft/releases/latest/download/FlatCraft-macos-universal.dmg), open it and drag FlatCraft onto Applications. FlatCraft signs the app with its Developer ID certificate, and Apple notarizes it, so macOS opens it without a warning. Homebrew also puts `flatcraft` on your PATH, so `flatcraft mcp` works in a terminal.

**Windows** (x64 or arm64). Download [FlatCraft-windows-x64.zip](https://github.com/jordiboehme/flatcraft/releases/latest/download/FlatCraft-windows-x64.zip) or [FlatCraft-windows-arm64.zip](https://github.com/jordiboehme/flatcraft/releases/latest/download/FlatCraft-windows-arm64.zip). Extract it and start `flatcraft.exe` from the new folder. The Windows builds are not signed, so SmartScreen may warn you: click "More info", then "Run anyway".

**Linux** (x64 or arm64). Download [FlatCraft-linux-x64.tar.gz](https://github.com/jordiboehme/flatcraft/releases/latest/download/FlatCraft-linux-x64.tar.gz) or [FlatCraft-linux-arm64.tar.gz](https://github.com/jordiboehme/flatcraft/releases/latest/download/FlatCraft-linux-arm64.tar.gz). Extract it with `tar -xzf` and start `flatcraft` from the new folder. It needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12 or newer), libxkbcommon, OpenGL (Mesa) and the desktop's file chooser portal for Open and Save. Most desktops have them. To cut over USB, Linux needs a udev rule that lets you use the plotter. FlatCraft shows the rule in the Machines panel while the plotter is not found: put it into `/etc/udev/rules.d/70-flatcraft.rules`, run `sudo udevadm control --reload-rules`, then plug the plotter in again. An old `70-silhouette.rules` can stay: it keeps working next to the new one.

Each file has its SHA-256 in [SHA256SUMS](https://github.com/jordiboehme/flatcraft/releases/latest/download/SHA256SUMS). The licence texts are in the app and in every archive.

## Build from source

You need Rust (rustup picks the right version from `rust-toolchain.toml`):

```sh
git clone https://github.com/jordiboehme/flatcraft.git
cd flatcraft
cargo test --workspace
cargo build --release
```

The app is `target/release/flatcraft`. Start it without arguments to open the window.

To write by hand with a release build of your own, run `.github/scripts/handwriting-model.sh` and start FlatCraft with `FLATCRAFT_HANDWRITING_MODEL=target/handwriting/ductus-base-1.fchw`.

On Linux you also need the window system headers:

```sh
sudo apt-get install libxkbcommon-dev libgl1-mesa-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libwayland-dev
```

## AI agents (MCP)

FlatCraft speaks [MCP](https://modelcontextprotocol.io) over stdio. Your agent's client starts it, so there's no server to run, no port and no token. Use the full path to the `flatcraft` binary.

For Claude Code:

```sh
claude mcp add flatcraft -- /path/to/flatcraft mcp --window
```

For Claude Desktop, add it to `claude_desktop_config.json` (Settings > Developer > Edit Config) and restart the app:

```json
{
  "mcpServers": {
    "flatcraft": {
      "command": "/path/to/flatcraft",
      "args": ["mcp", "--window"]
    }
  }
}
```

With `--window` the app opens and you watch the agent work. When the agent goes away, the window stays open with your work in it and says "Agent disconnected"; you close it when you are done. Without `--window` FlatCraft runs headless, which is fine for File Output once the machine has a folder, and it ends with the agent.

Everything a person can do, an agent can do too, from the same command list: import, trace, arrange, pick plotter, material and mat, simulate the knife, compare the cut orders, preview and send to File Output. The server has six tools:

| Tool | What it does |
|---|---|
| `version` | App version, the active plotter and material, and whether a window is open |
| `list_commands` | All commands, with an optional filter |
| `describe_command` | The full description and parameter schema of one command |
| `execute` | Runs a command as an agent |
| `document` | The state of the active document |
| `preview` | A PNG of the canvas, the cut path or the knife simulation |

Units are millimetres. The origin is the 0,0 of the grid printed on the mat, y points down.

An agent can read the journal (`journal.list`) and add a note to a job (`journal.note`), but can never change or remove anything in it: no note, no rating, no journal entry. An agent never rates a cut. The blade stays your call.

An agent can use the cut list, too: read it (`cut_list.get`), put a design on it (`cut_list.add`), change its name or number (`cut_list.set`), take it off (`cut_list.remove`) and cut several designs together (`cut_list.cut_together`). For the cut it needs the same yes from you as for any other cut.

When the vinyl stays on the mat, an agent can look up which jobs were cut on it (`earlier.get`) and place a new design around the ones you name (`around` in `arrange.auto`, `object.place_beside` and `cut_list.cut_together`). That counts for the one call. The ticks in the window stay yours.

An agent can't change your preferences. A cut started by an agent needs your click in the window, or a setting you turned on yourself. An agent can confirm that Eject was pressed, but only at a start check and only when you allowed agents to start jobs. An agent can't say that a plotter was switched off and on: only you can, in the window.

## Safety first

A cutting plotter has a blade, and a blade has no undo button. FlatCraft follows a few hard rules:

- **No calibration writes:** FlatCraft can't send the commands that change a plotter's factory calibration. A last check on every byte refuses anything it doesn't know.
- **No half jobs:** a job that was sent completely ends with "home", and FlatCraft follows the plotter until it is really done. A job you stop, or cancel on the plotter, asks for Eject before the next one. If a write breaks off halfway, FlatCraft sends nothing more to that plotter until you switch it off and on and say so in the window. Don't panic: Stop in FlatCraft ends the sending, but only the plotter's touchscreen or its power switch stops the knife.
- **People confirm real cuts:** a cut needs your click or a setting you turned on yourself, after a start check that shows machine, mat, material and blade before the knife moves. An agent can prepare a cut, but it can't start one on its own.
- **No quitting by accident:** while jobs are not finished, every way out asks first, and "Keep working" is the default. That includes Quit in the Dock and a logout or shutdown on macOS and Windows. Only a force quit (or "Shut down anyway" on Windows) cannot be stopped. FlatCraft also keeps the computer and its display awake while a knife cuts. No agent can quit the app.
- **No double knife correction:** the blade offset is corrected in exactly one place, on the plotter or in FlatCraft, never both.

With great power comes great responsibility. With great force comes a cut mat.

## Why

There's a Cameo 2 on my desk. It's years old and it still cuts fine. The vendor software will soon drop support for my system, and then it's a very precise paperweight.

Adam Savage likes to say that failure is always an option. Giving up on a working machine shouldn't be.

So FlatCraft is long-life software for the plotters we already own. It's in the spirit of the makers who share how they work: Adam Savage, Josef Průša, Laura Kampf, Felix Schelhasse, Simone Giertz and Jimmy DiResta. Build it, fix it, keep it running.

## Principles

Super massive stability stuff, as Felix Schelhasse would say. Here's FlatCraft's version:

- **Yours:** you bought the plotter, so you decide how it cuts. Your files, your machine, your settings. No account, no cloud, no subscription.
- **Local only:** no cloud services, no telemetry. Your designs stay on your machine.
- **Measured, not guessed:** cut quality gets tested with a knife simulator ([the numbers](docs/quality/benchmarks.md)), and with a ruler on real paper.
- **Clean licenses:** FlatCraft uses only libraries with permissive or MPL licenses.
- **Honest output:** when something can't be cut, FlatCraft says what and why.

## Inspired by software I love

- [PrusaSlicer](https://github.com/prusa3d/PrusaSlicer)
- [SolidCraft](https://github.com/tangency-labs/solidcraft)
- [ZigZag](https://github.com/simpsoka/zigzag)

Handwriting stands on the amazing work of Daniel Yordanov ([Ductus](https://github.com/milar111/Ductus)) and the researchers of the [IAM On-Line Handwriting Database](https://fki.tic.heia-fr.ch/databases/iam-on-line-handwriting-database). Thank you! The engine that holds the pen is [Gargot](https://github.com/jordiboehme/gargot), a small Rust crate of mine. The handwriting model comes from Ductus under the MIT License of its author, and it learned from the IAM On-Line Handwriting Database, which its authors offer for non-commercial research.

## Broken, missing or your plotter?

> "Every defect gets respect." - Laura Kampf

- **Something doesn't work:** [open a bug report](https://github.com/jordiboehme/flatcraft/issues/new?template=bug_report.yml). Attach the debug report: open the Debug panel (the bug button at the right end of the bar in Prepare, Jobs and Machines) and press "Save debug report...". Or attach the `.gpgl.txt` listing from File Output.
- **Your plotter isn't supported yet:** [ask for your plotter](https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml). Name the model and its USB IDs. [Help me support your plotter](docs/plotter-support.md) shows how to find them and what else helps.
  Every new plotter needs testing on the real machine. If you want more plotters supported, you can support the project on [Ko-fi](https://ko-fi.com/V7V31T6CL9) or [PayPal](https://paypal.me/jordiboehmelopez). Or send me a plotter. ;)
- **You have an idea:** "Maybe a toothbrush helmet isn't the answer, but at least you're asking the question." (Simone Giertz) [Request a feature](https://github.com/jordiboehme/flatcraft/issues/new?template=feature_request.yml). Tell what you want to do and what stops you today.

## Contributing

Help is welcome, most of all from people with a plotter on their desk. [CONTRIBUTING.md](CONTRIBUTING.md) covers how to build and test, the clean-room rule for protocol work and how to report a plotter that isn't supported yet. Open work is in [GitHub issues](https://github.com/jordiboehme/flatcraft/issues). For a security problem, read [SECURITY.md](SECURITY.md).

## Sponsors

FlatCraft is free and open source. If it saved your plotter from the bin, you can support the work here:

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/V7V31T6CL9)
[![PayPal](https://img.shields.io/badge/PayPal-sponsor-blue?logo=paypal)](https://paypal.me/jordiboehmelopez)

Tips also help buy new plotters to support, because each one must be bought before it can be tested.

Want to sponsor support for your plotter? [Open an issue](https://github.com/jordiboehme/flatcraft/issues) and let's talk.

## Disclaimer

FlatCraft drives a machine with a blade. Use it at your own risk: start with paper and a shallow blade, and keep a hand near the stop button. The software comes as is, without warranty (see the [license](LICENSE)).

## License

[MPL-2.0](https://www.mozilla.org/en-US/MPL/2.0/). FlatCraft was written from public protocol facts and its own notes, without copying code from other plotter drivers.

FlatCraft is independent. It is not affiliated with, sponsored by or endorsed by Silhouette America, Graphtec, Cricut, Brother, Jinka, Skycut, Monoprice, USCutter or Vevor. Silhouette, Cameo, Portrait, Silhouette Studio, Cricut, Design Space, Brother, ScanNCut, CanvasWorkspace, Jinka, Skycut, MakerCraft, USCutter and Vevor are trademarks of their owners, named only to describe compatibility.

> "You want to make something that the very next morning the minute you wake up you want to run to your shop and look at it." - Jimmy DiResta

*Keep cutting.*
