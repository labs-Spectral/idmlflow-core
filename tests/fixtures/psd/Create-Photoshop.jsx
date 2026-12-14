(function () {
  var folder = new File($.fileName).parent;
  var result = new File(folder + "/photoshop.txt");
  var previousDialogs = app.displayDialogs;
  var document = null;

  function fillLayer(name, color, bounds, opacity) {
    var layer = document.artLayers.add();
    layer.name = name;
    var ink = new SolidColor();
    ink.rgb.red = color[0];
    ink.rgb.green = color[1];
    ink.rgb.blue = color[2];
    var points = [];
    for (var i = 0; i < bounds.length; i++) {
      points.push([new UnitValue(bounds[i][0], "px"), new UnitValue(bounds[i][1], "px")]);
    }
    document.selection.select(points, SelectionType.REPLACE, 0, false);
    document.selection.fill(ink, ColorBlendMode.NORMAL, 100, false);
    document.selection.deselect();
    layer.opacity = opacity;
    return layer;
  }

  function savePsd(target) {
    var options = new PhotoshopSaveOptions();
    options.layers = true;
    options.alphaChannels = true;
    options.embedColorProfile = false;
    options.maximizeCompatibility = true;
    document.saveAs(new File(folder + target), options, true, Extension.LOWERCASE);
  }

  function savePng(target) {
    document.saveAs(new File(folder + target), new PNGSaveOptions(), true, Extension.LOWERCASE);
  }

  try {
    app.displayDialogs = DialogModes.NO;
    document = app.documents.add(
      new UnitValue(12, "px"), new UnitValue(8, "px"), 72,
      "IDMLFlow Photoshop composite qualification", NewDocumentMode.RGB,
      DocumentFill.TRANSPARENT, 1, BitsPerChannelType.EIGHT, "sRGB IEC61966-2.1");
    var blankLayer = document.activeLayer;
    fillLayer("Red", [240, 0, 0], [[1, 1], [7, 1], [7, 7], [1, 7]], 100);
    var overlay = fillLayer("Blue overlay", [0, 0, 240], [[4, 2], [11, 2], [11, 6], [4, 6]], 50);
    blankLayer.remove();
    savePsd("/Links/authored.psd");
    savePng("/photoshop-composite.png");
    overlay.visible = false;
    savePsd("/alternate/Links/authored.psd");
    savePng("/photoshop-alternate.png");
    if (!result.open("w")) throw Error("Could not write Photoshop result");
    result.writeln("OK Photoshop " + app.version + " " + document.width.as("px") + "x" + document.height.as("px"));
  } catch (error) {
    result.open("w");
    result.writeln("ERROR " + String(error) + " (line " + error.line + ")");
    throw error;
  } finally {
    result.close();
    if (document !== null) document.close(SaveOptions.DONOTSAVECHANGES);
    app.displayDialogs = previousDialogs;
  }
}());
