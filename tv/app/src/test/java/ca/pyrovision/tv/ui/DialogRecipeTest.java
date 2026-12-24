package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

// source-text: dialogs need a Context and a window; no Robolectric
public class DialogRecipeTest {
    private static final String SRC = "java/ca/pyrovision/tv/";

    @Test
    public void spinnerIsStyled() {
        String run = Res.body(SRC + "core/utils/SpinnerDialog.java", "public void run() {\n\n");
        int shown = run.indexOf("progress.show();");
        assertTrue(run, shown >= 0 && run.indexOf("PyroDialogs.style(progress);") > shown);
    }

    @Test
    public void errorDialogUsesTheAppsOk() {
        String dialog = Res.text(SRC + "core/utils/Dialog.java");
        assertFalse(dialog.contains("android.R.string.ok"));
        assertTrue(dialog.contains("BUTTON_POSITIVE, activity.getResources().getText(R.string.pyro_ok)"));
    }

    @Test
    public void backDoesWhatOkDoes() {
        String run = Res.body(SRC + "core/utils/Dialog.java", "public void run() {\n        if");
        assertTrue(run, run.contains("alert.setCancelable(true);"));
        int cancel = run.indexOf("alert.setOnCancelListener(");
        assertTrue(run, cancel >= 0 && run.indexOf("runOnDismiss.run();", cancel) < run.indexOf("alert.setButton("));
    }

    @Test
    public void theButtonsKeepClearOfTheCardsEdge() {
        assertEquals("@style/PyroDialog.ButtonBar", Res.style("PyroDialog").get("android:buttonBarStyle"));
        assertEquals(20f, Res.dp(Res.style("PyroDialog.ButtonBar").get("android:paddingBottom")), 0f);
        assertEquals(56f + 20f, Res.dp(Res.style("PyroDialog.ButtonBar").get("android:minHeight")), 0f);
    }

    @Test
    public void fireOsButtonsStayInsideTheCard() {
        String whole = Res.body(SRC + "ui/PyroDialogs.java", "private static void keepButtonsWhole(");
        int bar = whole.indexOf("if (!(buttons.getParent() instanceof ScrollView)) {");
        assertTrue(whole, bar >= 0 && whole.indexOf("fitTheScreenHighBox(d);", bar) > bar);
        String fit = Res.body(SRC + "ui/PyroDialogs.java", "private static void fitTheScreenHighBox(");
        int height = fit.indexOf("lp.height = ViewGroup.LayoutParams.MATCH_PARENT;");
        int guard = fit.indexOf("if (box == null || box.getLayoutParams().height <= 0) return;");
        assertTrue(fit, guard >= 0 && height > guard);
        assertTrue(fit, fit.contains("box.setPadding(box.getPaddingLeft(), gap, box.getPaddingRight(), gap);"));
        assertTrue(fit, fit.indexOf("box.setLayoutParams(lp);", height) > height);
    }

    @Test
    public void fireOsAlertFitsTheStreamMenu() {
        String menu = Res.body(SRC + "ui/PyroDialogs.java", "D inStreamMenu(");
        assertTrue(menu, menu.contains("fitTheNarrowWindow(d);"));
        String fit = Res.body(SRC + "ui/PyroDialogs.java", "private static void fitTheNarrowWindow(");
        int guard = fit.indexOf("if (panel == null || panel.getLayoutParams().width <= 0) return;");
        assertTrue(fit, guard >= 0 && fit.indexOf("lp.width = ViewGroup.LayoutParams.MATCH_PARENT;") > guard);
    }

    @Test
    public void forgetStartsOnCancel() {
        String forget = Res.body(SRC + "HomeActivity.java", "private void confirmForget()");
        assertTrue(forget, forget.contains("View cancel = d.getButton(AlertDialog.BUTTON_NEGATIVE);"));
        assertTrue(forget, forget.contains("if (cancel != null) cancel.requestFocus();"));
        assertEquals("nothing takes the focus back", 1, forget.split("requestFocus", -1).length - 1);
        assertTrue(forget, forget.contains(".setNegativeButton(R.string.pyro_pair_cancel, null)"));
    }
}
