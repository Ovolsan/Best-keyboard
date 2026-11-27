package ru.ovoli.bestkeyboard;

import android.graphics.PointF;
import java.util.List;

/**
 * Где живут окна панелей: в окне системной клавиатуры (`PanelLayer`) или каждая в своём окне
 * поверх экрана (`PanelWindows`, служба специальных возможностей — панели видны и без поля ввода).
 */
interface Panels {
    /** Панели по порядку: последняя — сверху. */
    List<KeyboardView> views();

    /** Показать эти панели в этом порядке (последняя — сверху); остальные убрать. */
    void setViews(List<KeyboardView> views);

    /** Левый верхний угол панели (в своих координатах — те же, что у `moveTo`). */
    PointF origin(KeyboardView v);

    /** Поставить панель левым верхним углом в точку (пока её тащат). */
    void moveTo(KeyboardView v, float x, float y);

    /** Панель поставили. */
    void settled();

    /** Место панели долями свободного места — его и запоминаем. */
    PointF fraction(KeyboardView v);

    /** Поставить панель (ещё не показанную) левым верхним углом в точку — для `switch:`. */
    void placeAt(String baseId, float x, float y);

    /** Размеры панелей поменялись — разложить заново. */
    void relayout();
}
