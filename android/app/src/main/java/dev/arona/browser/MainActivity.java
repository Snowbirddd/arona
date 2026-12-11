package dev.arona.browser;

import android.os.Bundle;
import android.view.View;
import androidx.core.view.WindowCompat;
import com.google.androidgamesdk.GameActivity;

public class MainActivity extends GameActivity {
    public WebHost webHost;

    static {
        System.loadLibrary("arona");
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Edge-to-edge: GPUI draws under the system bars and applies safe-area insets itself.
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        super.onCreate(savedInstanceState);
        webHost = new WebHost(this);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        View decor = getWindow().getDecorView();
        decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
    }
}
