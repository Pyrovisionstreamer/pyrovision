package ca.pyrovision.tv.stream;

import ca.pyrovision.tv.core.nvstream.input.ControllerPacket;

public final class PadFuse {
    public static class Pad {
        public boolean assignedControllerNumber;
        public short controllerNumber;
        public boolean mouseEmulationActive;
        public volatile boolean keysIn;

        public int inputMap = 0;
        public byte leftTrigger = 0x00;
        public byte rightTrigger = 0x00;
        public short rightStickX = 0x0000;
        public short rightStickY = 0x0000;
        public short leftStickX = 0x0000;
        public short leftStickY = 0x0000;
    }

    private final short controllerNumber;
    private final boolean mouseEmulation;

    public int inputMap;
    public byte leftTrigger, rightTrigger;
    public short leftStickX, leftStickY, rightStickX, rightStickY;

    public PadFuse(short controllerNumber, boolean mouseEmulation) {
        this.controllerNumber = controllerNumber;
        this.mouseEmulation = mouseEmulation;
    }

    public void add(Pad pad) {
        if (pad.assignedControllerNumber && pad.controllerNumber == controllerNumber
                && pad.mouseEmulationActive == mouseEmulation && !pad.keysIn) {
            fuse(pad);
        }
    }

    public void addDefault(Pad pad) {
        if (pad.controllerNumber == controllerNumber && !pad.keysIn) {
            fuse(pad);
        }
    }

    public static boolean samePad(Pad paused, Pad other, boolean touchpad, Pad noDevice) {
        if (paused == other) return true;
        return paused.assignedControllerNumber && other.assignedControllerNumber
                && paused.controllerNumber == other.controllerNumber
                && (touchpad || noDevice != null && (paused == noDevice || other == noDevice));
    }

    public static int mouseModeButtons(int inputMap) {
        return inputMap & ControllerPacket.SPECIAL_BUTTON_FLAG;
    }

    private void fuse(Pad pad) {
        inputMap |= pad.inputMap;
        leftTrigger |= maxByMagnitude(leftTrigger, pad.leftTrigger);
        rightTrigger |= maxByMagnitude(rightTrigger, pad.rightTrigger);
        leftStickX |= maxByMagnitude(leftStickX, pad.leftStickX);
        leftStickY |= maxByMagnitude(leftStickY, pad.leftStickY);
        rightStickX |= maxByMagnitude(rightStickX, pad.rightStickX);
        rightStickY |= maxByMagnitude(rightStickY, pad.rightStickY);
    }

    private static byte maxByMagnitude(byte a, byte b) {
        return Math.abs(a) > Math.abs(b) ? a : b;
    }

    private static short maxByMagnitude(short a, short b) {
        return Math.abs(a) > Math.abs(b) ? a : b;
    }
}
