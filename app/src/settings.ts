import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { enableFileName } from "./file-name";
import { enableFolder } from "./folder";
import { isolated, languageName, languages, onLanguage, text } from "./i18n";
import { applyLook } from "./look";
import { enableRecordingOptions } from "./recording-options";
import { saveChanges } from "./saving";
import { enableShortcuts } from "./shortcuts";
import { languageChoices } from "./text-language";
import "./styles/button.css";
import "./styles/settings.css";

export interface Settings {
  startWithWindows: boolean;
  language: string | null;
  theme: string;
  accent: string;
  hotkey: string;
  gifHotkey: string | null;
  askAboutHotkey: boolean;
  printScreenYields: boolean;
  detectWindows: boolean;
  windowTransparency: boolean;
  windowShadow: boolean;
  confirmations: string;
  enter: string;
  saveFolder: string | null;
  fileName: string;
  keepOutOfHistory: boolean;
  textJoinLines: boolean;
  textKeepIndentation: boolean;
  textLanguage: string | null;
  pinsInCaptures: boolean;
  gifFrameRate: number;
  gifLongestSide: number | null;
  gifTimeLimit: number;
  gifCursor: boolean;
  gifCountdown: boolean;
  gifCopy: boolean;
  gifWindow: boolean;
  releaseGpuWhileIdle: boolean;
  checkForUpdates: boolean;
  lastRegion: unknown;
}

const SWITCHES = [
  "startWithWindows",
  "askAboutHotkey",
  "detectWindows",
  "windowTransparency",
  "windowShadow",
  "pinsInCaptures",
  "keepOutOfHistory",
  "textJoinLines",
  "textKeepIndentation",
  "gifCursor",
  "gifCountdown",
  "gifCopy",
  "gifWindow",
  "releaseGpuWhileIdle",
  "checkForUpdates",
] as const;

const SAVED_WHILE_TYPING = "fileName";
const LOOK = new Set(["theme", "accent"]);

export async function showSettings(
  form: HTMLFormElement,
  error: HTMLElement,
): Promise<void> {
  const control = (name: string): Element | RadioNodeList | null =>
    form.elements.namedItem(name);
  const checked = (name: string): boolean => {
    const found = control(name);
    return found instanceof HTMLInputElement && found.checked;
  };
  const value = (name: string): string => {
    const found = control(name);
    return found instanceof HTMLInputElement ||
      found instanceof HTMLSelectElement ||
      found instanceof RadioNodeList
      ? found.value
      : "";
  };
  const setValue = (name: string, wanted: string): void => {
    const found = control(name);
    if (found instanceof HTMLSelectElement || found instanceof RadioNodeList) {
      found.value = wanted;
    }
  };
  const language = control("language");
  if (language instanceof HTMLSelectElement) {
    for (const code of languages) {
      const option = new Option(isolated(languageName(code)), code);
      option.lang = code;
      language.add(option);
    }
  }
  const warning: { said: (() => string) | null } = { said: null };
  const warn = (said: () => string): void => {
    warning.said = said;
    error.textContent = said();
    error.hidden = false;
  };
  const startError = document.getElementById("start-error");
  const startProblem: { heard: boolean; shown: string | null } = {
    heard: false,
    shown: null,
  };
  const showStartProblem = (problem: string | null): void => {
    startProblem.shown = problem;
    if (startError) {
      startError.textContent =
        problem === null
          ? ""
          : text("settings-start-problem", { reason: problem });
      startError.hidden = problem === null;
    }
  };
  const startOff = document.getElementById("start-off-note");
  const turnedOff = { byUser: false, asked: 0 };
  const showStartOff = (): void => {
    if (startOff) {
      startOff.hidden = !(turnedOff.byUser && checked("startWithWindows"));
    }
  };
  // Windows tells no one when Task Manager changes it, so it is read again when the window is back.
  const readStartOff = async (): Promise<void> => {
    const asked = ++turnedOff.asked;
    const byUser = await invoke<boolean>("start_turned_off_by_user").catch(
      () => false,
    );
    if (asked === turnedOff.asked) {
      turnedOff.byUser = byUser;
      showStartOff();
    }
  };
  const notifications = { off: false, asked: 0 };
  const showNotificationsOff = (): void => {
    const note = document.getElementById("notifications-off-note");
    if (note) {
      note.hidden = !(
        notifications.off && value("confirmations") === "notification"
      );
    }
  };
  const readNotificationsOff = async (): Promise<void> => {
    const asked = ++notifications.asked;
    const off = await invoke<boolean>("notifications_turned_off").catch(
      () => false,
    );
    if (asked === notifications.asked) {
      notifications.off = off;
      showNotificationsOff();
    }
  };
  const showIndentation = (): void => {
    const indentation = control("textKeepIndentation");
    if (indentation instanceof HTMLInputElement) {
      indentation.disabled = checked("textJoinLines");
    }
  };
  const showWindowOptions = (): void => {
    const transparency = control("windowTransparency");
    if (transparency instanceof HTMLInputElement) {
      transparency.disabled = !checked("detectWindows");
    }
    const shadow = control("windowShadow");
    if (shadow instanceof HTMLInputElement) {
      shadow.disabled =
        !checked("detectWindows") || !checked("windowTransparency");
    }
  };
  const reading: { installed: string[] | null; chosen: string | null } = {
    installed: null,
    chosen: null,
  };
  const showReadingLanguages = (): void => {
    const select = control("textLanguage");
    if (!(select instanceof HTMLSelectElement)) {
      return;
    }
    const choices = languageChoices(reading.installed, reading.chosen).map(
      ({ tag, name, missing }) => {
        if (missing) {
          const label = text("settings-text-language-missing", {
            language: name,
          });
          return new Option(label, tag);
        }
        const option = new Option(isolated(name), tag);
        option.lang = tag;
        return option;
      },
    );
    const automatic = new Option(text("settings-text-language-automatic"), "");
    select.replaceChildren(automatic, ...choices);
    select.value = reading.chosen ?? "";
  };
  const listed = { asked: 0 };
  const readReadingLanguages = async (): Promise<void> => {
    const asked = ++listed.asked;
    const installed = await invoke<string[]>("text_languages").catch(
      () => null,
    );
    if (
      asked === listed.asked &&
      installed !== null &&
      installed.join() !== reading.installed?.join()
    ) {
      reading.installed = installed;
      showReadingLanguages();
    }
  };
  void readReadingLanguages();
  onLanguage(() => {
    if (warning.said) {
      error.textContent = warning.said();
    }
    showStartProblem(startProblem.shown);
    showReadingLanguages();
  });
  const facts: Pick<
    Settings,
    "printScreenYields" | "lastRegion" | "checkForUpdates"
  > = {
    printScreenYields: false,
    lastRegion: null,
    checkForUpdates: false,
  };
  const shortcuts = await enableShortcuts(form);
  const recording = enableRecordingOptions(form);
  const folder = enableFolder(form);
  const fileName = enableFileName(form, () => {
    saver.changed();
  });
  const saver = saveChanges<Settings>({
    read: () => ({
      ...facts,
      startWithWindows: checked("startWithWindows"),
      language: value("language") || null,
      theme: value("theme"),
      accent: value("accent"),
      hotkey: value("hotkey"),
      gifHotkey: value("gifHotkey") || null,
      askAboutHotkey: checked("askAboutHotkey"),
      detectWindows: checked("detectWindows"),
      windowTransparency: checked("windowTransparency"),
      windowShadow: checked("windowShadow"),
      confirmations: value("confirmations"),
      enter: value("enter"),
      pinsInCaptures: checked("pinsInCaptures"),
      saveFolder: value("saveFolder") || null,
      fileName: fileName.valid(),
      keepOutOfHistory: checked("keepOutOfHistory"),
      textJoinLines: checked("textJoinLines"),
      textKeepIndentation: checked("textKeepIndentation"),
      textLanguage: value("textLanguage") || null,
      ...recording.read(),
      gifCursor: checked("gifCursor"),
      gifCountdown: checked("gifCountdown"),
      gifCopy: checked("gifCopy"),
      gifWindow: checked("gifWindow"),
      releaseGpuWhileIdle: checked("releaseGpuWhileIdle"),
      // An install from the Microsoft Store has no update switch, so the stored choice is kept.
      checkForUpdates:
        control("checkForUpdates") === null
          ? facts.checkForUpdates
          : checked("checkForUpdates"),
    }),
    send: async (wanted, shown) => {
      await invoke("set_settings", { settings: wanted, shown });
    },
    stored: () => invoke<[Settings, number]>("settings"),
    show: (settings) => {
      for (const name of SWITCHES) {
        const found = control(name);
        if (found instanceof HTMLInputElement) {
          found.checked = settings[name];
        }
      }
      showIndentation();
      showWindowOptions();
      reading.chosen = settings.textLanguage;
      showReadingLanguages();
      setValue("language", settings.language ?? "");
      setValue("theme", settings.theme);
      setValue("accent", settings.accent);
      setValue("confirmations", settings.confirmations);
      showNotificationsOff();
      setValue("enter", settings.enter);
      recording.show(settings);
      applyLook(settings.theme, settings.accent);
      facts.printScreenYields = settings.printScreenYields;
      facts.lastRegion = settings.lastRegion;
      facts.checkForUpdates = settings.checkForUpdates;
      shortcuts.show(settings.hotkey, settings.gifHotkey ?? "");
      folder.show(settings.saveFolder);
      fileName.show(settings.fileName);
    },
    failed: (reason) => {
      warn(() => text("settings-save-failed", { reason: String(reason) }));
    },
    cleared: () => {
      warning.said = null;
      error.hidden = true;
    },
  });
  try {
    await listen<string>("settings-not-saved", (event) => {
      saver.notSaved(event.payload);
    });
    await listen("settings-changed", () => {
      void saver.load().then(showStartOff, () => undefined);
    });
    await listen<string | null>("start-with-windows-problem", (event) => {
      startProblem.heard = true;
      showStartProblem(event.payload);
      void readStartOff();
    });
  } catch (reason) {
    warn(() => text("settings-watch-failed", { reason: String(reason) }));
  }
  await saver.load();
  const problem = await invoke<string | null>(
    "start_with_windows_problem",
  ).catch(() => null);
  if (!startProblem.heard) {
    showStartProblem(problem);
  }
  void readStartOff();
  void readNotificationsOff();
  window.addEventListener("focus", () => {
    void readStartOff();
    void readNotificationsOff();
    void readReadingLanguages();
  });
  form.addEventListener("change", (event) => {
    const target = event.target;
    if (
      (target instanceof HTMLInputElement ||
        target instanceof HTMLSelectElement) &&
      target.name !== "" &&
      target.name !== SAVED_WHILE_TYPING
    ) {
      saver.changed();
      if (LOOK.has(target.name)) {
        applyLook(value("theme"), value("accent"));
      }
      if (target.name === "startWithWindows") {
        showStartOff();
      }
      if (target.name === "textJoinLines") {
        showIndentation();
      }
      if (target.name === "confirmations") {
        showNotificationsOff();
      }
      if (
        target.name === "detectWindows" ||
        target.name === "windowTransparency"
      ) {
        showWindowOptions();
      }
      if (target.name === "textLanguage") {
        reading.chosen = value("textLanguage") || null;
      }
    }
  });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
  });
}
