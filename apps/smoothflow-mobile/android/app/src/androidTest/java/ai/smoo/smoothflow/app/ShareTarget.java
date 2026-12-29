package ai.smoo.smoothflow.app;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.widget.TextView;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;

/**
 * Says what it was given. Java, because it runs outside the tests' process, where the test's package
 * has no Kotlin library.
 */
public class ShareTarget extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView words = new TextView(this);
        words.setPadding(40, 300, 40, 40);
        words.setText(said());
        setContentView(words);
    }

    @SuppressWarnings("deprecation")
    private String said() {
        Uri uri = getIntent().getParcelableExtra(Intent.EXTRA_STREAM);
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] part = new byte[4096];
            for (int n; (n = in.read(part)) > 0; ) all.write(part, 0, n);
            return "Given " + uri.getLastPathSegment() + " as " + getIntent().getType() + ": " + all.toString("UTF-8");
        } catch (Exception e) {
            return "Refused: " + e;
        }
    }
}
