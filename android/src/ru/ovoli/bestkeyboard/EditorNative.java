package ru.ovoli.bestkeyboard;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.text.InputType;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Toast;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.net.UnknownHostException;

/**
 * Окно на Rust (egui) — NativeActivity. Своё поле ввода у неё не принимает текст от клавиатуры,
 * поэтому рядом лежит невидимый «мост»: текст (commitText) он передаёт в Rust, а ⌫ и Enter
 * уходят обычными событиями клавиш, которые NativeActivity сама отдаёт в Rust.
 */
public final class EditorNative extends NativeActivity {
    static {
        // NativeActivity грузит библиотеку сама, но так Java находит её функции nativeText.
        System.loadLibrary("best_keyboard");
    }

    static final String EXTRA_PANEL = "panel";
    /** Открыть вкладку «Настройки». */
    static final String EXTRA_SETTINGS = "settings";
    private static final int PICK_FOLDER = 1;
    private static final int STORAGE = 2;

    static native void nativeText(String text);

    /** Вставка от клавиатуры: текст буфера обмена Android (в Rust — как Ctrl+V). */
    static native void nativePaste(String text);

    static native void nativeStartPanel(String id);

    static native void nativeClipboard(String text);

    static native void nativeInsets(int top, int bottom);

    static native void nativeStartSettings();

    /** Файлы настроек заменили целиком — редактору перечитать их. */
    static native void nativeReload();

    /** Приложения с ярлыком: строка на приложение — название, табуляция, пакет. */
    static native void nativeApps(String apps);

    /** Папка настроек (до запуска Rust и когда она переехала в «Apps data»). */
    static native void nativeConfigDir(String dir);

    /**
     * 0 — клавиатура не включена в Android, 1 — включена, 2 — включена и выбрана; бит 4 — стрелка
     * тачпада, бит 8 — настройки в «Apps data».
     */
    static native void nativeImeStatus(int status);

    private TextBridge bridge;
    /** Где сейчас настройки. */
    private File dir;

    @Override
    protected void onCreate(Bundle saved) {
        // До super.onCreate: там запускается Rust и сразу открывает нужную панель.
        // Это и окно приложения (значок на рабочем столе): при первом запуске — панели по умолчанию.
        dir = Storage.configDir(this);
        Storage.ensureDefaults(this, dir);
        Storage.migrate(Storage.prefs(this), dir);
        nativeConfigDir(dir.getPath());
        intent(getIntent());
        super.onCreate(saved);
        // Для «Показывать с программами»: приложения с ярлыком (в фоне — их бывает много).
        new Thread(() -> {
            android.content.pm.PackageManager pm = getPackageManager();
            Intent main = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
            StringBuilder b = new StringBuilder();
            for (android.content.pm.ResolveInfo r : pm.queryIntentActivities(main, 0)) {
                String name = String.valueOf(r.loadLabel(pm)).replace('\t', ' ').replace('\n', ' ');
                b.append(name).append('\t').append(r.activityInfo.packageName).append('\n');
            }
            nativeApps(b.toString());
        }).start();
        bridge = new TextBridge(this);
        addContentView(bridge, new ViewGroup.LayoutParams(1, 1));
        immersive();
        // Клавиатура (и свайп от края) возвращает строку состояния и навигацию, а флаги сбрасываются —
        // спрятать их снова, когда система их показала.
        getWindow().getDecorView().setOnSystemUiVisibilityChangeListener(vis -> {
            if ((vis & View.SYSTEM_UI_FLAG_FULLSCREEN) == 0) rehide();
        });
        // Окно рисуется во весь экран: Rust оставляет место под строку состояния, нижнюю панель
        // и клавиатуру (её высота приходит сюда же, пока она открыта).
        getWindow().getDecorView().setOnApplyWindowInsetsListener((v, in) -> {
            nativeInsets(in.getSystemWindowInsetTop(), in.getSystemWindowInsetBottom());
            // Клавиатуру открыли или убрали («Назад» — без нашего ведома): панели системы — снова спрятать.
            rehide();
            return v.onApplyWindowInsets(in);
        });
    }

    @Override
    protected void onResume() {
        super.onResume();
        immersive();
        checkDir();
        imeStatus();
    }

    /** Дали доступ к файлам — настройки переехали в «Apps data»: редактору открыть их там. */
    private void checkDir() {
        File d = Storage.configDir(this);
        if (d.equals(dir)) return;
        dir = d;
        Storage.ensureDefaults(this, dir);
        nativeConfigDir(dir.getPath());
        nativeReload();
        toast("Настройки теперь в папке " + dir.getPath());
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == STORAGE) {
            checkDir();
            imeStatus();
        }
    }

    /** Редактор уже открыт (он один), а клавиатура просит другую панель или настройки. */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        intent(intent);
    }

    private static void intent(Intent i) {
        String panel = i.getStringExtra(EXTRA_PANEL);
        if (panel != null) nativeStartPanel(panel);
        boolean alias = i.getComponent() != null && i.getComponent().getClassName().endsWith(".Settings");
        if (alias || i.getBooleanExtra(EXTRA_SETTINGS, false)) nativeStartSettings();
    }

    /** Включена ли Best keyboard в Android и выбрана ли — для раздела «Клавиатура Android». */
    private void imeStatus() {
        InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        boolean enabled = false;
        if (imm != null) {
            for (InputMethodInfo i : imm.getEnabledInputMethodList()) {
                if (i.getPackageName().equals(getPackageName())) enabled = true;
            }
        }
        String current = Settings.Secure.getString(getContentResolver(), Settings.Secure.DEFAULT_INPUT_METHOD);
        boolean selected = current != null && current.startsWith(getPackageName() + "/");
        // Стрелка тачпада — служба специальных возможностей: включена ли она.
        String services = Settings.Secure.getString(getContentResolver(), Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES);
        boolean pointer = services != null && services.contains(getPackageName() + "/");
        boolean shared = Storage.sharedAccess(this);
        nativeImeStatus((selected ? 2 : enabled ? 1 : 0) | (pointer ? 4 : 0) | (shared ? 8 : 0));
    }

    // --- Кнопки раздела «Клавиатура Android» (зовёт Rust) -----------------------------------------

    public void openImeSettings(boolean unused) {
        runOnUiThread(() -> startActivity(new Intent(Settings.ACTION_INPUT_METHOD_SETTINGS)));
    }

    public void openAccessibility(boolean unused) {
        runOnUiThread(() -> startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)));
    }

    /** Попросить доступ к файлам, чтобы держать настройки в «Apps data». */
    public void sharedStorage(boolean unused) {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= 30) {
                try {
                    startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                            Uri.parse("package:" + getPackageName())));
                } catch (RuntimeException e) {
                    startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                }
            } else {
                requestPermissions(new String[] {android.Manifest.permission.WRITE_EXTERNAL_STORAGE}, STORAGE);
            }
        });
    }

    public void pickIme(boolean unused) {
        runOnUiThread(() -> {
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null) imm.showInputMethodPicker();
        });
    }

    public void importFolder(boolean unused) {
        runOnUiThread(() -> startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), PICK_FOLDER));
    }

    public void resetDefaults(boolean unused) {
        runOnUiThread(() -> {
            try {
                Storage.resetDefaults(this, Storage.configDir(this));
                toast("Стандартные панели возвращены");
            } catch (IOException e) {
                toast("Не получилось: " + e.getMessage());
            }
            nativeReload();
        });
    }

    // --- Проверка обновлений (зовёт Rust) ------------------------------------------------------------

    /**
     * GET по HTTPS — из потока Rust, не из главного. Ответ: код ответа, перевод строки, тело;
     * ошибка сети — «0», перевод строки, что случилось.
     */
    public String httpGet(String url) {
        HttpURLConnection c = null;
        try {
            c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(10000);
            c.setReadTimeout(15000);
            c.setRequestProperty("Accept", "application/vnd.github+json");
            c.setRequestProperty("User-Agent", "Best-keyboard");
            int code = c.getResponseCode();
            InputStream in = code >= 400 ? c.getErrorStream() : c.getInputStream();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            if (in != null) {
                byte[] buf = new byte[16 * 1024];
                int n;
                while ((n = in.read(buf)) > 0 && out.size() < (4 << 20)) out.write(buf, 0, n);
                in.close();
            }
            return code + "\n" + out.toString("UTF-8");
        } catch (UnknownHostException e) {
            return "0\nнет интернета";
        } catch (SocketTimeoutException e) {
            return "0\nне ответил вовремя";
        } catch (Exception e) {
            return "0\n" + (e.getMessage() != null ? e.getMessage() : e.getClass().getSimpleName());
        } finally {
            if (c != null) c.disconnect();
        }
    }

    /** Открыть адрес в браузере: страницу выпуска, APK. */
    public String openUrl(String url) {
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            } catch (RuntimeException e) {
                toast("Не открылся браузер: " + e.getMessage());
            }
        });
        return null;
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK_FOLDER || result != RESULT_OK || data == null || data.getData() == null) return;
        Uri tree = data.getData();
        File dir = Storage.configDir(this);
        new Thread(() -> {
            String msg;
            try {
                int n = Storage.copyTree(getContentResolver(), tree, DocumentsContract.getTreeDocumentId(tree), dir, 0);
                msg = n == 0 ? "В папке нет файлов настроек (settings.toml, panels/*.toml)" : "Скопировано файлов: " + n;
            } catch (Exception e) {
                msg = "Не получилось: " + e.getMessage();
            }
            String m = msg;
            runOnUiThread(() -> {
                toast(m);
                nativeReload();
            });
        }).start();
    }

    private void toast(String s) {
        Toast.makeText(this, s, Toast.LENGTH_LONG).show();
    }

    /**
     * Остановка NativeActivity ждёт ответа от потока Rust, а окно egui (winit) его не даёт и создаётся
     * лишь раз за жизнь процесса — Android зависал. Поэтому редактор живёт в своём процессе
     * (`:editor`), а выход — это завершение процесса: правки уже записаны, следующий запуск начнётся
     * с чистого, клавиатуру (другой процесс) это не задевает.
     */
    private static void quit() {
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        quit();
    }

    /** Во весь экран: строка состояния и панель навигации спрятаны, свайп от края показывает их на время. */
    @SuppressWarnings("deprecation")
    private void immersive() {
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
    }

    /** Спрятать строку состояния и навигацию чуть погодя (сразу система показывает их снова). */
    private void rehide() {
        View v = getWindow().getDecorView();
        v.removeCallbacks(hideBars);
        v.postDelayed(hideBars, 600);
    }

    private final Runnable hideBars = this::immersive;

    @Override
    public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        if (focus) {
            immersive();
            // Окно выбора клавиатуры закрылось — обновить состояние.
            imeStatus();
        }
        // «Вставить кнопки» в редакторе берёт текст буфера обмена Android.
        if (!focus) return;
        android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm != null && cm.hasPrimaryClip() && cm.getPrimaryClip() != null && cm.getPrimaryClip().getItemCount() > 0) {
            CharSequence t = cm.getPrimaryClip().getItemAt(0).coerceToText(this);
            if (t != null) nativeClipboard(t.toString());
        }
    }

    /** Текст буфера обмена Android ("" — пусто). */
    static String clipText(Context c) {
        android.content.ClipboardManager cm = (android.content.ClipboardManager) c.getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm == null || !cm.hasPrimaryClip()) return "";
        android.content.ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return "";
        CharSequence t = clip.getItemAt(0).coerceToText(c);
        return t != null ? t.toString() : "";
    }

    /** Из Rust: текст буфера обмена сейчас (кнопки «Вставить», вставка в поле). */
    public String clipboardText(String unused) {
        try {
            return clipText(this);
        } catch (RuntimeException e) {
            return "";
        }
    }

    /** Из Rust: скопировали в редакторе — положить в буфер обмена Android. */
    public String setClipboard(String text) {
        runOnUiThread(() -> {
            android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null) cm.setPrimaryClip(android.content.ClipData.newPlainText("Best keyboard", text));
        });
        return "";
    }

    /** Из Rust: «Назад», а закрывать поверх редактора нечего — выйти (правки уже сохранены). */
    public void exit(boolean unused) {
        runOnUiThread(() -> {
            // Сначала сказать системе, что окно закрыто (иначе она перезапустит его), потом — выйти.
            finish();
            quit();
        });
    }

    /** Из Rust: egui хочет ввод с клавиатуры (поле в фокусе) или больше не хочет. */
    public void showKeyboard(boolean show) {
        runOnUiThread(() -> {
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm == null) return;
            if (show) {
                bridge.requestFocus();
                imm.restartInput(bridge);
                imm.showSoftInput(bridge, 0);
            } else {
                imm.hideSoftInputFromWindow(bridge.getWindowToken(), 0);
            }
            rehide();
        });
    }

    /** Невидимое поле: принимает ввод клавиатуры Android и отдаёт его в Rust. */
    static final class TextBridge extends View {
        TextBridge(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo out) {
            out.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            out.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_ACTION_NONE;
            return new BaseInputConnection(this, false) {
                @Override
                public boolean commitText(CharSequence text, int newCursorPosition) {
                    if (text.length() > 0) nativeText(text.toString());
                    return true;
                }

                @Override
                public boolean setComposingText(CharSequence text, int newCursorPosition) {
                    // Подсказок нет: набираемое слово сразу отдаётся как текст.
                    return commitText(text, newCursorPosition);
                }

                @Override
                public boolean deleteSurroundingText(int before, int after) {
                    for (int i = 0; i < before; i++) key(KeyEvent.KEYCODE_DEL);
                    for (int i = 0; i < after; i++) key(KeyEvent.KEYCODE_FORWARD_DEL);
                    return true;
                }

                @Override
                public boolean performEditorAction(int action) {
                    key(KeyEvent.KEYCODE_ENTER);
                    return true;
                }

                // Вставка от клавиатуры (Ctrl+V, клавиша «Вставить», пункт меню): у egui на Android свой
                // пустой буфер обмена, поэтому текст берётся у Android и приходит в Rust вставкой.
                @Override
                public boolean sendKeyEvent(KeyEvent e) {
                    int code = e.getKeyCode();
                    boolean paste = code == KeyEvent.KEYCODE_PASTE
                            || (code == KeyEvent.KEYCODE_V && e.isCtrlPressed() && !e.isAltPressed())
                            || (code == KeyEvent.KEYCODE_INSERT && e.isShiftPressed());
                    if (!paste) return super.sendKeyEvent(e);
                    if (e.getAction() == KeyEvent.ACTION_DOWN && e.getRepeatCount() == 0) paste();
                    return true;
                }

                @Override
                public boolean performContextMenuAction(int id) {
                    if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) {
                        paste();
                        return true;
                    }
                    return super.performContextMenuAction(id);
                }

                private void paste() {
                    String t = clipText(getContext());
                    if (!t.isEmpty()) nativePaste(t);
                }

                private void key(int code) {
                    sendKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, code));
                    sendKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, code));
                }
            };
        }
    }
}
