(function () {
  var folder = new File($.fileName).parent;
  var result = new File(folder + "/indesign.txt");
  var previousDialogs = app.scriptPreferences.userInteractionLevel;
  var document = null;
  try {
    app.scriptPreferences.userInteractionLevel = UserInteractionLevels.NEVER_INTERACT;
    document = app.documents.add(false);
    var page = document.pages.item(0);
    var main = page.textFrames.add({geometricBounds: [36, 36, 400, 500]});
    var story = main.parentStory;
    story.contents = "Photoshop composite qualification\r";
    function place(label, changeVisibility) {
      var line = story.insertionPoints.lastItem();
      line.contents = label + "\r";
      var frame = story.insertionPoints.lastItem().rectangles.add({geometricBounds: [0, 0, 16, 24]});
      var image = frame.place(new File(folder + "/Links/authored.psd"), false)[0];
      var overlay = image.graphicLayerOptions.graphicLayers.itemByName("Blue overlay");
      if (!overlay.isValid || !overlay.originalVisibility || !overlay.currentVisibility) {
        throw Error("Original layer state was unavailable for " + label);
      }
      if (changeVisibility) {
        overlay.currentVisibility = false;
        image = frame.images.item(0);
        overlay = image.graphicLayerOptions.graphicLayers.itemByName("Blue overlay");
        if (!overlay.isValid || overlay.currentVisibility) throw Error("Unable to change placement layer");
      }
      result.writeln(label + ": original=true, current=" + overlay.currentVisibility);
      story.insertionPoints.lastItem().contents = "\r";
    }
    if (!result.open("w")) throw Error("Could not write InDesign result");
    place("Default layer visibility", false);
    place("Overridden layer visibility", true);
    if (!new File(folder + "/photoshop-placement.idml").exists) {
      document.exportFile(ExportFormat.INDESIGN_MARKUP, new File(folder + "/photoshop-placement.idml"), false);
    }
    function placeDirect(filename) {
      story.insertionPoints.lastItem().contents = filename + "\r";
      var frame = story.insertionPoints.lastItem().rectangles.add({geometricBounds: [0, 0, 16, 24]});
      frame.place(new File(folder + "/Links/" + filename), false);
      story.insertionPoints.lastItem().contents = "\r";
    }
    placeDirect("native.tif");
    placeDirect("native.png");
    placeDirect("native.jpg");
    document.exportFile(ExportFormat.INDESIGN_MARKUP, new File(folder + "/mixed-media.idml"), false);
    result.writeln("OK InDesign " + app.version);
  } catch (error) {
    result.open("a");
    result.writeln("ERROR " + String(error) + " (line " + error.line + ")");
    throw error;
  } finally {
    result.close();
    if (document !== null) document.close(SaveOptions.NO);
    app.scriptPreferences.userInteractionLevel = previousDialogs;
  }
}());
