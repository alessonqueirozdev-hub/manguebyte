# Hand tests

What CI cannot do, as short checklists a person runs. Everything CI can do is
already in [HOST_TESTS.md](HOST_TESTS.md) (what has been tried, and found) and
in the workflows; this page is what is still owed, in the order that gets the
most done for the least time. Each checklist says which item of
[TECH_DEBT.md](TECH_DEBT.md) it pays back, and the last section is a template
for writing the result down.

## Before any of them

1. **Get the builds.** Nothing is built on your computer. On GitHub, open
   *Actions → Hand-test builds → Run workflow* on the commit to be tested (or
   take the latest run of the branch), wait for it to finish, and download the
   artifact for your system:

   | Artifact | For |
   |---|---|
   | `hand-tests-windows` | A (REAPER), C (MIDI keyboard), D (WASAPI exclusive) |
   | `hand-tests-linux` | B (a Linux DAW), C (MIDI keyboard) |
   | `hand-tests-android` | E (a phone) |

   Each holds `BUILD.txt` (the commit and the run that built it),
   `SHA256SUMS`, this page, the install script and, in `bin`, the programs the
   checklists run. Write down the commit from `BUILD.txt`: every result is
   about that commit.
2. **Close the host before installing.** A plugin a running host has loaded
   cannot be replaced (the first REAPER session lost time to that).
3. **Reinstall before each session.** An old build left in the plugin folder
   once looked like a bug (the output ceiling, 19 October 2026).
4. **Real audio devices play silence.** The programs here never play anything
   audible on a device, and never record to disk. The Behringer UMC is never
   opened by any of them: the hardware tests refuse any device whose name says
   `UMC` or `Behringer`, and so should you.
5. **A step that fails is a result.** Write down what you saw, and go on to the
   next step; do not fix the setup to make it pass.

Mark each step **ok**, **FAIL** or **skipped**, with a few words for anything
that is not ok.

---

## A. REAPER 7.82 on Windows

Pays back [TECH_DEBT.md](TECH_DEBT.md) item 56 and, for the editors, items 40
and 41 to 43. Takes about 40 minutes. You need: REAPER 7.82, the
`hand-tests-windows` artifact, a MIDI keyboard for A8 (REAPER's own virtual
keyboard, Alt+B, will do for the rest).

**Install**

1. Close REAPER. In the artifact folder run
   `powershell -ExecutionPolicy Bypass -File install-windows.ps1`. It copies
   Mangue Pluck, Mangue Duck and Mangue Divisions (CLAP and VST 3 each) into
   `%LOCALAPPDATA%\Programs\Common\CLAP` and `…\VST3`.
2. Start REAPER. *Options → Preferences → Plug-ins → CLAP*: **Clear cache and
   re-scan**. *Plug-ins → VST*: make sure `%LOCALAPPDATA%\Programs\Common\VST3`
   is in the VST paths, then **Clear cache / re-scan**.
3. *Add FX* on a new track: the three plugins are listed in both formats, with
   the vendor "Manguebyte"; Mangue Pluck is listed as an instrument.

**Editors** (A4 to A6 are the item-56 tests)

4. Mangue Duck, CLAP, then VST 3: add it to a track and press **UI** (or
   open its FX window). The editor opens at 440 × 210 (at 100 % display
   scaling), shows its title and knobs, and draws without flicker. Drag the
   *Depth* knob: the value shown changes, and REAPER's *Param* list shows the
   same value. Close the window and open it again twice.
5. Mangue Pluck, CLAP, then VST 3: add it to a track with a MIDI item (or arm
   the track and use Alt+B). The editor opens at 520 × 260. Hold a note and
   drag *Cutoff*: the sound changes while you drag, and the knob's value in
   REAPER's *Param* list follows. Do the same with *Level*.
6. With the Pluck editor open, remove the plugin from the track. REAPER does
   not crash or hang. With a Duck editor open, close REAPER's project (no
   save): it does not crash.

**Parameters, MIDI and rendering**

7. VST 3 Mangue Pluck, *Param* button: count the parameters REAPER lists, and
   write down how many are Pluck's own six and how many are controllers
   ("MIDI CC …", "Pitch Bend"…). Item 56 expects 6 + 13. Do the same for the
   CLAP version (expected: 6).
8. Pitch wheel and sustain on another channel, with a keyboard, for CLAP and
   for VST 3: set the track's input to *MIDI → your keyboard → Channel 2* (the
   keyboard on channel 2, or REAPER's virtual keyboard with its channel set to
   2). Hold a note and move the pitch wheel: the pitch follows. Hold a note,
   press the sustain pedal, release the key: the note keeps sounding until the
   pedal is up. Then repeat on channel 1 and say whether the two behave alike.
   For VST 3 also hold a note on channel 1 *while* moving the wheel on
   channel 2, and say whether the channel-1 note bends too (item 54 says it
   does when the controllers are shared).
9. Two offline renders, compared bit for bit (item 42): on one track put
   Mangue Pluck (CLAP) with a MIDI item of about 25 seconds with many
   overlapping notes (hold keys down while recording, or draw a chord
   progression with a long release). *File → Render*: 44100 Hz, 2 channels,
   *32-bit FP*, the whole project, with *Write BWF* and *Include project
   filename in metadata* off. Render to `a.wav`, then again to `b.wav` without
   changing anything. Run
   `powershell -ExecutionPolicy Bypass -File compare-wavs.ps1 a.wav b.wav`
   and write down its last line. Repeat with the VST 3. Item 42 saw the two
   renders agree for the first 12.8 seconds and then differ by one float
   32 unit; the new bundles should agree throughout.
10. Open the project's FX chain with the Pluck, change *Cutoff*, save the
    project, close REAPER, open the project: the value is back (state), for
    both formats.

---

## B. A Linux DAW

Pays back item 44 (no LV2 host but the framework's own has run an LV2 plugin
made with it) and the Linux half of item 56. Takes about 30 minutes.
You need: Ardour 8 or newer (LV2 and VST 3) and, if you have it, REAPER for
Linux (CLAP and VST 3); `lilv-utils` (`lv2ls`, `lv2info`); optionally `jalv`.

**Install**

1. `./install-linux.sh` in the artifact folder: it copies the bundles to
   `~/.clap`, `~/.vst3` and `~/.lv2`.
2. `lv2ls | grep manguebyte` lists three URIs
   (`urn:manguebyte:org.manguebyte.pluck`, `….duck`, `….divisions`).
   `lv2info urn:manguebyte:org.manguebyte.pluck` prints its ports.
   Write down any warning either prints.

**LV2 in Ardour** (the first LV2 host that did not come with the framework)

3. Ardour: *Window → Plugin Manager → Rescan*. The three plugins are listed
   as LV2 and as VST 3.
4. Add a MIDI track with *Mangue Pluck* (LV2). Open its generic controls:
   six sliders named as in REAPER, with the units shown. Play notes from the
   MIDI keyboard (or Ardour's virtual keyboard): sound comes out. Move
   *Cutoff* while a note plays: the sound changes.
5. Add *Mangue Duck* (LV2) after a track that plays; put the track into its
   sidechain input. The meter drops by the depth you set when the sidechain
   plays, and the plugin is transparent when it does not.
6. Automate *Cutoff* (draw a ramp over eight bars) and play: the slider moves
   with it and the sound follows.
7. Save the session, close Ardour, open it: the plugin settings are back.
   Note whether Ardour shows the value the plugin was left at (item 46 says
   a restored state may not reach the host's slider).
8. Ardour, the same with VST 3 Mangue Pluck: its editor opens (520 × 260),
   you can drag a knob, and it closes without a crash.

**CLAP and VST 3 in REAPER for Linux** (skip if you do not have it)

9. Repeat A4 to A8 with the Linux build (REAPER → *Options → Preferences →
   Plug-ins → CLAP / VST* for the paths `~/.clap` and `~/.vst3`).

**jalv, the plain LV2 host** (optional)

10. With JACK or PipeWire running, `jalv urn:manguebyte:org.manguebyte.duck`
    (or `pw-jack jalv.gtk3 …`): the plugin loads, its controls appear, and
    audio passes when you connect it. Write down any message jalv prints.

---

## C. A MIDI keyboard

Pays back item 13. Takes 10 minutes. Windows (A's artifact), Linux (B's) or
both. You need a MIDI keyboard with a pitch wheel, a modulation wheel and, if
possible, a sustain pedal.

1. Plug the keyboard in and switch it on *before* starting anything.
2. Run `bin/list_audio_devices` (`list_audio_devices.exe` on Windows): the keyboard is
   listed under *MIDI inputs*. Write down its name and id.
3. Run `bin/midi_check`. It lists the ports, opens the first one (give it a
   number or part of the name to choose another) and asks, one at a time, for:
   three key presses, a soft and a hard key, the pitch wheel both ways, the
   modulation wheel, the pedal, aftertouch and a second channel. For each it
   prints every message it gets, then *seen* or *not seen*. The first four are
   required; the last three are optional. Paste its last block of output.
4. Run `bin/devices-hardware --ignored --test-threads 1 --nocapture midi`
   (`devices-hardware.exe` on Windows): the tests whose names contain `midi`
   open the keyboard's port and a virtual port. Write down which pass.
5. Unplug the keyboard while `midi_check` is waiting for a gesture, and plug
   it in again: the program either goes on or ends with an error, never
   hangs. Write down which.

---

## D. WASAPI exclusive, input and duplex

Pays back item 123. Takes 30 minutes. Windows only (`hand-tests-windows`).
You need a Windows machine with an audio interface or a built-in codec that
has both an output and an input, and a way to unplug or disable one of them.
**Not the Behringer UMC** (the tests refuse it); a laptop's own Realtek or
similar is what output was tried on.

**Set up Windows**

1. *Settings → System → Sound → (the device) → More sound settings → the
   device → Properties → Advanced*: **Allow applications to take exclusive
   control of this device** is ticked, for the output and for the input.
   *Privacy → Microphone*: desktop apps may use the microphone. Close every
   program that plays or records.
2. Run `bin\list_audio_devices.exe`. From *Audio outputs* and *Audio inputs* copy the
   ids of the output and input you chose (the part starting with `{0.0.0.` for
   an output and `{0.0.1.` for an input; the `wasapi:` before it is optional).
3. In a command prompt in the artifact folder:
   `set MANGUEBYTE_WASAPI_DEVICE=<output id>` and
   `set MANGUEBYTE_WASAPI_INPUT_DEVICE=<input id>`.

**Run**

4. `bin\wasapi-hardware.exe --test-threads 1 --nocapture`. It runs output,
   input and duplex in exclusive mode, in turn. Output plays silence and input
   is counted, never recorded. Write down which tests pass and paste the
   lines that start with `report:` or mention a format.
5. `bin\devices-exclusive.exe --test-threads 1 --nocapture`: the same through
   the device manager. Write down which pass.
6. Run step 4 again with only the output variable set, then only the input
   variable set (`set MANGUEBYTE_WASAPI_INPUT_DEVICE=` empties it): each test
   whose variable is unset must pass without opening anything.

**What real drivers answer** (the codes item 123 has never seen)

7. *Refusal because the device is in use.* Open *Sound Recorder* (or any
   program that takes the input in exclusive mode, or a second copy of step 4
   in another window) and start recording, then run step 4. Write down the
   error the test reports (the item expects `InUse`).
8. *Refusal because exclusive mode is off.* Untick *Allow applications to
   take exclusive control* for the input, run step 4, and write down the
   error (expected `NotAllowed`). Tick it again.
9. *Refusal because the microphone is denied.* Turn off *Privacy → Microphone
   → Let desktop apps access your microphone*, run step 4, write down the
   error. Turn it back on.
10. Unplug the interface (or disable the device in *Sound settings*) *while*
    step 4's duplex test runs a long stream (re-run it and do this within the
    first second): write down whether the test reports a lost device cleanly
    or hangs.

---

## E. An Android phone

Pays back the AAudio and AMidi side of items 13 and 74 (neither has run on a phone).
Takes 20 minutes. You need an Android phone (Android 10 or newer; AMidi needs
API 29), a USB cable, and `adb` (the Android platform-tools) on the computer.
There is no Android app yet: the programs run from the adb shell, as the
`shell` user, which is enough for AAudio but may be refused the microphone and
MIDI devices. A refusal is a result.

1. On the phone: *Settings → About → tap Build number seven times*, then
   *Developer options → USB debugging* on. Connect the cable and accept the
   computer's key on the phone.
2. `adb devices` lists the phone as `device`.
3. In the `hand-tests-android` artifact folder, run `./run-on-android.sh`
   (on Windows, from Git Bash or WSL). It pushes the programs to
   `/data/local/tmp/manguebyte`, prints the phone's model and Android version,
   runs `list_audio_devices` and then the hardware tests with `--ignored`, and
   removes everything. The output is in `android-results.txt`.
4. Plug a headset or earphones in and run it again, then with Bluetooth
   headphones connected. Write down whether *list_audio_devices* shows the device
   and whether the output tests pass on each.
5. Optional, with a USB MIDI keyboard on an OTG adapter: run
   `adb shell /data/local/tmp/manguebyte/midi_check` after step 3 has pushed
   the files (re-run it without the last cleanup line of the script, or push
   `bin/midi_check` yourself).

Send `android-results.txt` and the phone's model with the result.

---

## F. iOS

Not testable by hand yet: the framework has no iOS application project, and
a test program cannot be started on an iPhone without one. The iOS job in CI
builds for `aarch64-apple-ios`; it does not run. This stays in
[TECH_DEBT.md](TECH_DEBT.md) (items 13 and 74) until an Xcode wrapper exists.

---

## Writing the result down

Copy the block below into a message to the session that asked for the test
(or into the pull request), once for each of A to E that you ran. It is
turned into a section of [HOST_TESTS.md](HOST_TESTS.md) with the date and the
commit, and the items of [TECH_DEBT.md](TECH_DEBT.md) that it pays back are
changed: a step that was **ok** removes the sentence that said it was owed,
and a **FAIL** becomes an item of its own.

```text
Hand test: <A REAPER | B Linux DAW | C MIDI keyboard | D WASAPI | E Android>
Date:      <day month year>
Build:     commit <first 7 characters from BUILD.txt>, artifact <name>, run <number>
Machine:   <system and version; host and its version; audio device; keyboard; phone model>

Step  Result            Notes (what you saw; error text; numbers)
A1    ok
A2    ok
A4    FAIL              editor opened at 440x210 but black until I moved the mouse
A7    ok                VST 3 lists 6 + 13; CLAP lists 6
...

Anything else that was odd:
<free text, with screenshots or files attached if you can>
```

A result is only as good as its commit: if `BUILD.txt` says a different commit
from the one being asked about, say so.
