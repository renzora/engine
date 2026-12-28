package com.renzora.runtime;

import android.os.Bundle;
import android.os.Process;
import android.view.WindowManager;

import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;

import com.google.androidgamesdk.GameActivity;

/**
 * The game's activity: GameActivity runs the native library, and this adds what
 * a game needs from Android around it.
 */
public class MainActivity extends GameActivity {
    /** Whether this process has already started the engine. */
    private static boolean started = false;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // The engine can start only once per process: a second start panics on
        // state the first one left behind. Android may still create a second
        // activity here (seen when the system relaunched the game over itself),
        // so give that one a process of its own.
        if (started) {
            Process.killProcess(Process.myPid());
            return;
        }
        started = true;
        super.onCreate(savedInstanceState);

        // Nobody touches the screen during a cutscene or with a gamepad.
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        // Draw under a camera notch instead of leaving a black bar beside it.
        WindowManager.LayoutParams attributes = getWindow().getAttributes();
        attributes.layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        getWindow().setAttributes(attributes);
        hideSystemBars();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        // The bars come back after a dialog, the keyboard or an app switch.
        if (hasFocus) {
            hideSystemBars();
        }
    }

    @Override
    protected void onDestroy() {
        // Android keeps the process after the activity closes and would reopen
        // the game in it, which is the second start described above. Ending it
        // here also skips the wait for a native thread that never returns.
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }

    private void hideSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        WindowInsetsControllerCompat bars =
                WindowCompat.getInsetsController(getWindow(), getWindow().getDecorView());
        bars.setSystemBarsBehavior(
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        bars.hide(WindowInsetsCompat.Type.systemBars());
    }
}
