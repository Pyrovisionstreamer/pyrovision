// Pyrovision design tokens for the Windows setup and uninstall EXEs (VibeshineInstaller.cs,
// WPF built in code). The only file of the bootstrapper that may hold colour values:
// check_theme_tokens.py fails on a colour literal anywhere else, and on a palette value
// here that is not in Pyrovision's design tokens (docs/design/ui-guidelines.md, Look.dc.html,
// tv/.../pyro_colors.xml, host/app/src/style.css).
//
// Upstream colour -> token (role). Alpha on upstream's translucent fills was dropped: the
// sections are opaque Pyrovision panels; only the overlay scrim keeps the design's alpha.
//
//   #060A18                      -> Night        (window ground, gradient start)
//   #0E1424, #0C1222             -> Charcoal     (gradient middle/end)
//   #0A101E                      -> Night        (title bar)
//   #34405E                      -> EdgeMid      (title bar bottom line)
//   #3A4C7A                      -> PanelRaised  (title button hover)
//   #E02E5A / White              -> Red / OnAccent (title close hover / its glyph)
//   #0E1424 @238                 -> Charcoal     (main card)
//   #6366F1 @145                 -> Edge         (main card border)
//   #6366F1 @44, #8085FF @112    -> Panel, Edge  (install/driver sections)
//   #38BDF8 @34/38, #639DDB @92  -> PanelDim, EdgeMid (tips and status cards)
//   #58687C @120                 -> Edge         (footer divider)
//   #040812 @172                 -> Scrim        (overlay, #8C0F0B11)
//   #0A1020, #566692             -> Panel, EdgeHover (overlay dialog, its border)
//   #6366F1                      -> Peach        (primary button, accent bar, progress)
//   #A5B4FC                      -> Bubblegum    (primary button border)
//   #818CF8, #C7D2FE             -> Peach, Text  (primary hover fill, hover border)
//   #E11D48, #FB7185             -> Red, Red     (destructive button fill, border)
//   #F43F5E, #FDA4AF             -> Red, Text    (destructive hover fill, hover border)
//   #F5F9FF on accent buttons    -> OnAccent     (label on peach/red; white fails AA there)
//   #10182A, #52608D             -> Panel, Edge  (secondary buttons)
//   #0A101E, #606FAB             -> Sink, EdgeHover (install path field)
//   #10182A, #080E1C + #52608D   -> Sink, Edge   (read-only SSH command, license text)
//   #18223A                      -> Sink         (auto-close progress track)
//   White, #F5F9FF, #E0ECFF,
//   #E8EFFD, #E2EBFA             -> Text         (titles, labels, values, button text)
//   #D2DEF2, #D3DCF6, #D1DEF1,
//   #CBDBF1                      -> TextSoft     (dialog message, help, tips, details)
//   #BED0EC, #B0CFEE, #A5B4FC    -> TextMuted    (hints, STATUS overline, auto-close hint)
//   status #F5F9FF / #93C5FD /
//   #10B981 / #FBBF24 / #FFB2C4  -> Text / Lilac / Green / Amber / Red
//
// Font: Outfit (OFL, assets/fonts) with Segoe UI as fallback; see FontFamily below.
using System;
using System.Globalization;
using System.Reflection;
using System.Windows;
using System.Windows.Media;

namespace VibepolloInstaller {
  internal static class PyrovisionTheme {
    // Palette: names and values as in docs/design/ui-guidelines.md (pyro_<snake_name>).
    public static readonly Color Night = Hex("#140F16");
    public static readonly Color Charcoal = Hex("#17121A");
    public static readonly Color Panel = Hex("#211A25");
    public static readonly Color PanelRaised = Hex("#2A2130");
    public static readonly Color PanelDim = Hex("#1D171F");
    public static readonly Color Sink = Hex("#0F0B11");
    public static readonly Color Edge = Hex("#3A2F40");
    public static readonly Color EdgeMid = Hex("#2E2533");
    public static readonly Color EdgeHover = Hex("#5A4A63");
    public static readonly Color Text = Hex("#FFF7FB");
    public static readonly Color TextSoft = Hex("#C9BECC");
    public static readonly Color TextMuted = Hex("#B8ADBB");
    public static readonly Color OnAccent = Hex("#17121A");
    public static readonly Color Peach = Hex("#FFB38A");
    public static readonly Color Bubblegum = Hex("#FF8FC7");
    public static readonly Color Lilac = Hex("#B9A2FF");
    public static readonly Color Green = Hex("#7CF5A8");
    public static readonly Color Amber = Hex("#FFC46B");
    public static readonly Color Red = Hex("#FF6B7A");
    public static readonly Color Scrim = Hex("#8C0F0B11");
    public static readonly Color EdgeSoft = Hex("#2A2230");
    public static readonly Color TextFaint = Hex("#9A8F9E");
    public static readonly Color TextDisabled = Hex("#6F6474");
    public static readonly Color Mint = Hex("#8FF0D2");
    public static readonly Color PeachEdge = Hex("#5A3E33");
    public static readonly Color GreenEdge = Hex("#2F5A42");
    public static readonly Color AmberEdge = Hex("#5E4A26");
    public static readonly Color RedEdge = Hex("#63303A");
    // Status tints behind a status colour (badges and notes in Installer.dc.html / Uninstall.dc.html)
    public static readonly Color GreenTint = Hex("#15241C");
    public static readonly Color AmberTint = Hex("#241D12");
    public static readonly Color RedTint = Hex("#261519");

    // Asked once, as the brushes below do
    public static readonly bool ContrastTheme = SystemParameters.HighContrast;

    // Ground
    public static readonly Brush WindowBackground = Solid(Role(Night, SystemColors.WindowColor));
    public static readonly Brush TitleBarBackground = Solid(Role(Night, SystemColors.WindowColor));
    public static readonly Brush TitleBarBorder = Solid(Role(EdgeSoft, SystemColors.WindowTextColor));
    public static readonly Brush TitleBarText = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush TitleButtonHoverBackground = Solid(Role(PanelRaised, SystemColors.WindowColor));
    public static readonly Brush TitleCloseHoverBackground = Solid(Role(Red, SystemColors.HighlightColor));
    public static readonly Brush TitleCloseHoverText = Solid(Role(OnAccent, SystemColors.HighlightTextColor));
    public static readonly Brush CardBackground = Solid(Role(Charcoal, SystemColors.WindowColor));
    public static readonly Brush CardBorder = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush SectionBackground = Solid(Role(Panel, SystemColors.WindowColor));
    public static readonly Brush SectionBorder = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush InfoBackground = Solid(Role(PanelDim, SystemColors.WindowColor));
    public static readonly Brush InfoBorder = Solid(Role(EdgeMid, SystemColors.WindowTextColor));
    public static readonly Brush Divider = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush OverlayScrim = Solid(Role(Scrim, SystemColors.WindowColor));
    public static readonly Brush DialogBackground = Solid(Role(Panel, SystemColors.WindowColor));
    public static readonly Brush DialogBorder = Solid(Role(EdgeHover, SystemColors.WindowTextColor));

    // Setup pages (docs/design/Installer.dc.html, Uninstall.dc.html): body on charcoal, title bar
    // and footer on night with a soft edge, cards on panel dim.
    public static readonly Brush PageBackground = Solid(Role(Charcoal, SystemColors.WindowColor));
    public static readonly Brush TitleBarCaption = Solid(Role(TextMuted, SystemColors.WindowTextColor));
    public static readonly Brush TitleBarGlyph = Solid(Role(TextSoft, SystemColors.WindowTextColor));
    public static readonly Brush FooterBackground = Solid(Role(Night, SystemColors.WindowColor));
    public static readonly Brush FooterBorder = Solid(Role(EdgeSoft, SystemColors.WindowTextColor));
    public static readonly Brush WindowBorder = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush PageCardBackground = Solid(Role(PanelDim, SystemColors.WindowColor));
    public static readonly Brush PageCardBorder = Solid(Role(EdgeMid, SystemColors.WindowTextColor));
    public static readonly Brush TagBorder = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush TagText = Solid(Role(TextSoft, SystemColors.WindowTextColor));
    public static readonly Brush OpenSourceTagBorder = Solid(Role(GreenEdge, SystemColors.WindowTextColor));
    public static readonly Brush OpenSourceTagText = Solid(Role(Mint, SystemColors.WindowTextColor));
    public static readonly Brush VersionNewBorder = Solid(Role(PeachEdge, SystemColors.WindowTextColor));
    public static readonly Brush VersionNewText = Solid(Role(Peach, SystemColors.WindowTextColor));
    public static readonly Brush MarkFlame = Solid(Role(Bubblegum, SystemColors.HighlightColor));
    public static readonly Brush MarkLens = Solid(Role(Peach, SystemColors.HighlightColor));
    public static readonly Brush MarkGlint = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush IconStroke = Solid(Role(TextSoft, SystemColors.WindowTextColor));
    public static readonly Brush FocusRing = Solid(Role(Bubblegum, SystemColors.HighlightColor));
    public static readonly Brush LinkText = Solid(Role(Peach, SystemColors.WindowTextColor));
    public static readonly Brush SuccessBadgeBackground = Solid(Role(GreenTint, SystemColors.WindowColor));
    public static readonly Brush SuccessBadgeBorder = Solid(Role(GreenEdge, SystemColors.WindowTextColor));
    public static readonly Brush SuccessGlyph = Solid(Role(Green, SystemColors.WindowTextColor));
    public static readonly Brush DangerBadgeBackground = Solid(Role(RedTint, SystemColors.WindowColor));
    public static readonly Brush DangerBadgeBorder = Solid(Role(RedEdge, SystemColors.WindowTextColor));
    public static readonly Brush DangerGlyph = Solid(Role(Red, SystemColors.WindowTextColor));
    public static readonly Brush WarningNoteBackground = Solid(Role(AmberTint, SystemColors.WindowColor));
    public static readonly Brush WarningNoteBorder = Solid(Role(AmberEdge, SystemColors.WindowTextColor));
    public static readonly Brush WarningGlyph = Solid(Role(Amber, SystemColors.WindowTextColor));
    public static readonly Brush SuccessNoteBackground = Solid(Role(GreenTint, SystemColors.WindowColor));
    public static readonly Brush SuccessNoteBorder = Solid(Role(GreenEdge, SystemColors.WindowTextColor));
    // Progress steps: done (green check on a green tint), now (peach arc on a mid edge), to do
    // (a disabled-colour ring: never text).
    public static readonly Brush StepDoneBackground = Solid(Role(GreenTint, SystemColors.WindowColor));
    public static readonly Brush StepDoneEdge = Solid(Role(Green, SystemColors.WindowTextColor));
    public static readonly Brush StepNowTrack = Solid(Role(EdgeMid, SystemColors.WindowTextColor));
    public static readonly Brush StepNowArc = Solid(Role(Peach, SystemColors.HighlightColor));
    public static readonly Brush StepTodoEdge = Solid(Role(TextDisabled, SystemColors.GrayTextColor));
    // Check boxes and radio buttons: a sink well with a hover edge; on = bubblegum, dark mark.
    public static readonly Brush ToggleBackground = Solid(Role(Sink, SystemColors.WindowColor));
    public static readonly Brush ToggleBorder = Solid(Role(EdgeHover, SystemColors.WindowTextColor));
    public static readonly Brush ToggleOnBackground = Solid(Role(Bubblegum, SystemColors.HighlightColor));
    public static readonly Brush ToggleMark = Solid(Role(OnAccent, SystemColors.HighlightTextColor));

    // Text
    public static readonly Brush TextPrimary = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush TextSecondary = Solid(Role(TextSoft, SystemColors.WindowTextColor));
    public static readonly Brush TextHint = Solid(Role(TextMuted, SystemColors.WindowTextColor));

    // Fields
    public static readonly Brush InputBackground = Solid(Role(Sink, SystemColors.WindowColor));
    public static readonly Brush InputText = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush InputBorder = Solid(Role(EdgeHover, SystemColors.WindowTextColor));
    public static readonly Brush InputCaret = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush ReadOnlyFieldBorder = Solid(Role(Edge, SystemColors.WindowTextColor));

    // Buttons
    public static readonly Brush ButtonBackground = Solid(Role(Panel, SystemColors.WindowColor));
    public static readonly Brush ButtonText = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush ButtonBorder = Solid(Role(Edge, SystemColors.WindowTextColor));
    public static readonly Brush PrimaryBackground = Solid(Role(Peach, SystemColors.HighlightColor));
    public static readonly Brush PrimaryBorder = Solid(Role(Bubblegum, SystemColors.HighlightColor));
    public static readonly Brush PrimaryText = Solid(Role(OnAccent, SystemColors.HighlightTextColor));
    public static readonly Brush PrimaryHoverBackground = Solid(Role(Peach, SystemColors.HighlightColor));
    public static readonly Brush PrimaryHoverBorder = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush DangerBackground = Solid(Role(Red, SystemColors.HighlightColor));
    public static readonly Brush DangerBorder = Solid(Role(Red, SystemColors.WindowTextColor));
    public static readonly Brush DangerText = Solid(Role(OnAccent, SystemColors.HighlightTextColor));
    public static readonly Brush DangerHoverBackground = Solid(Role(Red, SystemColors.HighlightColor));
    public static readonly Brush DangerHoverBorder = Solid(Role(Text, SystemColors.WindowTextColor));
    // Setup pages: primary is the peach-to-bubblegum gradient with dark text; disabled primary
    // is a raised panel with faint text; "danger" is red text on a normal button.
    public static readonly Brush PrimaryGradient = SystemParameters.HighContrast ? Solid(Role(Peach, SystemColors.HighlightColor)) : Gradient(Peach, Bubblegum);
    public static readonly Brush PrimaryDisabledBackground = Solid(Role(PanelRaised, SystemColors.WindowColor));
    public static readonly Brush PrimaryDisabledBorder = Solid(Role(Edge, SystemColors.GrayTextColor));
    public static readonly Brush PrimaryDisabledText = Solid(Role(TextFaint, SystemColors.GrayTextColor));
    public static readonly Brush ButtonHoverBackground = Solid(Role(PanelRaised, SystemColors.WindowColor));
    public static readonly Brush DangerOutlineText = Solid(Role(Red, SystemColors.WindowTextColor));

    // Progress
    public static readonly Brush ProgressFill = Solid(Role(Peach, SystemColors.HighlightColor));
    public static readonly Brush ProgressTrack = Solid(Role(Sink, SystemColors.WindowColor));
    public static readonly Brush ProgressGradient = SystemParameters.HighContrast ? Solid(Role(Peach, SystemColors.HighlightColor)) : Gradient(Peach, Bubblegum);

    // Status line
    public static readonly Brush StatusNormal = Solid(Role(Text, SystemColors.WindowTextColor));
    public static readonly Brush StatusBusy = Solid(Role(Lilac, SystemColors.WindowTextColor));
    public static readonly Brush StatusSuccess = Solid(Role(Green, SystemColors.WindowTextColor));
    public static readonly Brush StatusWarning = Solid(Role(Amber, SystemColors.WindowTextColor));
    public static readonly Brush StatusError = Solid(Role(Red, SystemColors.WindowTextColor));

    // Type. Outfit is not installed on Windows: build_bootstrapper.ps1 packs the TTFs from
    // assets/fonts into "<assembly name>.g.resources" (the resource container that WPF's
    // pack://application: URIs read; msbuild would normally generate it), keyed
    // "fonts/outfit_<weight>.ttf". WPF enumerates that folder like a font directory and
    // groups the three static faces by their typographic family name "Outfit" (400/500/600),
    // so FontWeights.SemiBold picks the real SemiBold face. Nothing is written to disk.
    // A build without the container (the regression harnesses) and any glyph Outfit lacks
    // fall back to Segoe UI.
    public const string FontFamilyName = "Outfit";
    public const string FallbackFontFamilyName = "Segoe UI";
    public const string MonoFontFamilyName = "Consolas";

    private static FontFamily _fontFamily;
    private static FontFamily _monoFontFamily;

    public static FontFamily FontFamily {
      get {
        if (_fontFamily == null) {
          _fontFamily = CreateFontFamily();
        }
        return _fontFamily;
      }
    }

    public static FontFamily MonoFontFamily {
      get {
        if (_monoFontFamily == null) {
          _monoFontFamily = new FontFamily(MonoFontFamilyName);
        }
        return _monoFontFamily;
      }
    }

    // True when this EXE carries the WPF resource container with the Outfit fonts.
    public static bool HasEmbeddedFonts {
      get {
        try {
          var assembly = Application.ResourceAssembly ?? Assembly.GetEntryAssembly();
          return assembly != null
            && assembly.GetManifestResourceInfo(assembly.GetName().Name + ".g.resources") != null;
        } catch {
          return false;
        }
      }
    }

    private static FontFamily CreateFontFamily() {
      // First used by the window constructor, after Program.Main created the Application,
      // so the pack://application: scheme is registered.
      if (HasEmbeddedFonts) {
        try {
          return new FontFamily(
            new Uri("pack://application:,,,/"),
            "./fonts/#" + FontFamilyName + ", " + FallbackFontFamilyName);
        } catch {
        }
      }
      return new FontFamily(FallbackFontFamilyName);
    }

    // Windows' colour in place of ours while a contrast theme is on. The brushes ask once, when
    // setup starts: a theme changed after that shows in the next start.
    public static Color Role(Color brand, Color system) {
      return SystemParameters.HighContrast ? system : brand;
    }

    private static Color Hex(string value) {
      var hexDigits = value.TrimStart('#');
      var argb = uint.Parse(hexDigits, NumberStyles.HexNumber, CultureInfo.InvariantCulture);
      if (hexDigits.Length == 6) {
        argb |= 0xFF000000u;
      }
      return Color.FromArgb((byte)(argb >> 24), (byte)(argb >> 16), (byte)(argb >> 8), (byte)argb);
    }

    private static Brush Gradient(Color start, Color end) {
      var brush = new LinearGradientBrush(start, end, new Point(0, 0.5), new Point(1, 0.5));
      brush.Freeze();
      return brush;
    }

    private static Brush Solid(Color color) {
      var brush = new SolidColorBrush(color);
      brush.Freeze();
      return brush;
    }
  }
}
