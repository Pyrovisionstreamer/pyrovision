package ca.pyrovision.tv.core.binding.input.virtual_controller;

import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.ui.Res;

public class GearClearOfStickTest {
    // The gear is above the stick. VirtualControllerLookTest pins its size and corner
    @Test
    public void theGearLeavesTheLeftStickAlone() {
        float target = Res.dp(Res.value("dimen", "pyro_touch_target"));
        for (float density : new float[] {1.5f, 2f, 2.625f, 3f, 3.5f, 4f}) {
            for (int dp = 350; dp <= 600; dp++) {
                int height = Math.round(dp * density);
                int gear = Math.round(target * density);
                int size = VirtualControllerConfigurationLoader.screenScale(
                        VirtualControllerConfigurationLoader.ANALOG_SIZE, height);
                int x = VirtualControllerConfigurationLoader.screenScale(
                        VirtualControllerConfigurationLoader.ANALOG_L_BASE_X, height) + size / 2;
                int y = VirtualControllerConfigurationLoader.screenScale(
                        VirtualControllerConfigurationLoader.ANALOG_L_BASE_Y, height) + size / 2;
                float radius = AnalogStick.touchRadius(size, VirtualControllerElement.strokeWidth(height));
                double corner = Math.hypot(Math.max(0, x - gear), Math.max(0, y - gear));
                assertTrue(dp + "dp at " + density + ": corner " + corner + ", stick " + radius, corner > radius);
            }
        }
    }
}
